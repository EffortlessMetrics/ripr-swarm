//! Reveal-stage classification: decides whether the related tests observe and
//! discriminate the changed behavior.
//!
//! [`reveal_outcome`] is the entry point. It grades each related test's
//! assertions against the probe (exact value, error variant, field, collection,
//! effect observer) and reports the observe and discriminate [`StageEvidence`]
//! plus whether the owner's return value was pinned. Reach, infect and
//! propagate are owned by sibling modules; this file only judges the oracle.
//! Evidence stays conservative: an assertion that cannot be tied to the
//! changed behavior is withheld rather than credited.

use super::super::rust_index::{
    OracleFact, OracleTextShape, TestSummary, extract_identifier_tokens, has_oracle_text_shape,
    is_inequality_assertion,
};

use super::arm_selection::ArmSelector;
use super::builder_override::{
    EarlierWrite, KeyedFallback, OwnerCall, changed_struct_literal_fields, is_literal_key,
    literals_equal, overridden_fields_read, setter_names, struct_literal_field_texts,
    struct_literal_fields,
};
use super::owner_value_sink::{OwnerValueFlow, bool_field_assertion, owner_field_value_flow};
use super::propagation_witness::{
    assertion_field_collection_reads, assertion_keyed_getter_reads,
    assertion_observes_direct_collection_in_test_for_probe, direct_collection_mutation_receiver,
    field_collection_insert_key, field_collection_write_appends, field_collection_write_path,
};
use super::reach::{invokes_opaque_macro, is_proximity_only};
use super::rust_string_literals;
use super::text::changed_error_variant;
use crate::analysis::classifier::oracle_binds_sink_identity;
use crate::analysis::extract::{group_end, mask_comments_and_strings};
use crate::domain::*;

/// #14562 / #14701: the owner's source line at a predicate or
/// field_construction probe on a record the owner returns, with the
/// admission a bare `assert!` field pin of it must pass.
#[derive(Clone, Copy)]
pub(in crate::analysis) struct RecordFieldLine<'a> {
    pub(in crate::analysis) line: &'a str,
    /// The shared execution and macro-binding admission (a dead, shadowed
    /// or `should_panic` assertion pins nothing). The classifier's family
    /// gate does not apply it to a bare `assert!` for these families, so
    /// the field pin asks for it itself.
    pub(in crate::analysis) pin_admitted: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
}

/// Shared oracle provenance at the reveal admission boundary. The same
/// execution/macro decision also gates predicate boundary pairing; it applies
/// before token, strength, observation, or owner-pin confirmation.
pub(in crate::analysis) struct ReturnOracleAdmission<'a> {
    /// #9766: the trait double demonstrably retains this call's argument in
    /// the exact subsequently asserted field. It grants neither reach nor strength.
    pub(in crate::analysis) recording_double_observed:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// A changed returned closure or unsafe Display format edit needs its
    /// admitted owner pin; token coincidence cannot confirm discrimination.
    pub(in crate::analysis) returned_closure_pin_required: bool,
    /// Identity through primitive Boolean negation or an exact integer encoding.
    pub(in crate::analysis) primitive_bool_projected_result_identity:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    pub(in crate::analysis) owner_return_pin: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// #9766: this exact assertion passed the fixture-receiver owner gate
    /// itself, not merely some other owner-pin route (chain entry, display,
    /// field projection, fallible check). Only this per-assertion fact may
    /// back the literal-fixture propagation claim.
    pub(in crate::analysis) fixture_receiver_pin: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// #9870: a Result.map callback runs only on Ok. Token coincidence in
    /// an unrelated assertion cannot establish that callback's observation.
    pub(in crate::analysis) owner_return_pin_required: bool,
    /// Exact wrapper assertion observing the boundary of a private boolean
    /// whole-return tail (#9849). Separate from direct owner-pin credit.
    pub(in crate::analysis) wrapper_return_pin: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// #13037: an exact pin of a bare owner call that statically runs into
    /// the branch whose tail returns the changed expression, so the pinned
    /// value is that expression's value (`base * 2` under `if express`).
    pub(in crate::analysis) reached_tail_pin: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    pub(in crate::analysis) assertion_admitted: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// Assertion-local binding for a known typed trait dispatch. `None` means
    /// no such dispatch; `Some(false)` withholds kind-only credit even on a
    /// direct explicit-next call. Unknown calls cannot supply this authority.
    pub(in crate::analysis) assertion_has_known_implicit_observer:
        &'a dyn Fn(&TestSummary, &OracleFact) -> Option<bool>,
    /// Whether the assertion's macros are the standard ones (no visible
    /// binding rebinds `assert_ne!`, `assert!` or `matches!`). Consulted
    /// only before a RIPR-SPEC-0231 sibling exclusion is credited.
    pub(in crate::analysis) sibling_exclusion_admitted:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// Whether a test related only by file or module may run the owner
    /// (#6297). One that cannot, by any name path, does not confirm a match
    /// arm while another related test reaches the owner.
    pub(in crate::analysis) proximity_may_reach_owner: &'a dyn Fn(&TestSummary) -> bool,
    /// #11552: whether the assertion's own calls tie it to a different indexed
    /// function (`tb.reduce(2500)` for a changed arm of `consume`) and to no
    /// function that can reach the owner. A shared enum variant named in such
    /// an assertion is that function's result, not the owner's, so a test
    /// related only by file or module cannot confirm the arm through it, even
    /// when the test makes some unindexed call that might reach the owner.
    /// A local the assertion reads (`let r = tb.reduce(2500); assert_eq!(r, ..)`)
    /// stands for its single immutable initializer (#12056).
    pub(in crate::analysis) assertion_pins_other_function:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// #15476: whether the spelled function path, called in this assertion, is
    /// a free function whose result is a pure function of its primitive
    /// arguments (`TransitiveReachIndex::assertion_calls_closed_constant`).
    /// An unconditional assertion that compares only such calls on literal
    /// arguments computes a constant, so reveal drops it the way it drops a
    /// literal-only assertion (#14968).
    pub(in crate::analysis) closed_constant_call:
        &'a dyn Fn(&TestSummary, &OracleFact, &str) -> bool,
    /// Names the changed owner's signature binds. A test can never hold
    /// the owner's parameter, so for a value probe a shared parameter name
    /// confirms observation only in an assertion that calls the owner
    /// (#5830: `subtotal` in `tax(subtotal)` matched an unrelated
    /// `subtotal(3, 100)` test).
    pub(in crate::analysis) owner_parameters: &'a [String],
    /// Whether a function of this name transitively calls the changed
    /// owner. An equality whose one side calls the owner and whose other
    /// side reaches it computes its expected value through the changed
    /// code, so the two sides move together (RIPR-SPEC-0035
    /// self-computed expected value, #5830). The first argument is the
    /// type a call names (`Money` in `Money::new(8)`), when it names one:
    /// such a call reaches the owner only through that type's function.
    pub(in crate::analysis) expected_reaches_owner: &'a dyn Fn(Option<&str>, &str) -> bool,
    /// RIPR-SPEC-0035: the value an expected operand `(test, operand)`
    /// stands for when it names a test `let` binding or a workspace
    /// `const`/`static` the scan can read, so the equality is judged as if
    /// that value were written in place of the name.
    pub(in crate::analysis) expected_operand_value:
        &'a dyn Fn(&TestSummary, &str) -> Option<String>,
    /// RIPR-SPEC-0094 Part D: whether an effect observer can carry the state
    /// the changed effect writes (`EffectStateCarrier::admits`). Consulted
    /// only for effect families after `effect_observer_confirms`.
    pub(in crate::analysis) effect_state_carried: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// Affirmative call-site/established-carrier binding, never absence of a veto.
    pub(in crate::analysis) effect_observer_identity: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    pub(in crate::analysis) value_observer_identity: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// RIPR-SPEC-0040 builder override (#6613): whether the owner type's
    /// method `(type, setter, field)` plainly stores its argument in the
    /// field (`builder_override::setter_plainly_writes`). Only a verified
    /// setter defeats a changed default.
    pub(in crate::analysis) setter_writes_field: &'a dyn Fn(&str, &str, &str) -> bool,
    /// Exact projected mutable argument read through the shared collection observer.
    pub(in crate::analysis) collection_argument_observed:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// #7697: whether the assertion compares, whole, the field collection the
    /// owner pushes the probe's literal onto
    /// (`activation::pushed_collection_compared_whole`), the rule activation
    /// already applies. Only consulted for `field_construction` probes.
    pub(in crate::analysis) successful_push_call: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    pub(in crate::analysis) pushed_literal_observed: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// RIPR-SPEC-0228 (#14407): whether the assertion reads, exactly, the
    /// plain field the changed assignment writes (`self.n = 1`), from the
    /// binding the test called the owner on, after that call and with no
    /// rewrite between (`activation::assigned_field_read_confirms`, the rule
    /// activation and the repository seam already apply). Only consulted for
    /// `field_construction` probes; it does not depend on the field's name
    /// being long enough to count as a token match.
    pub(in crate::analysis) assigned_field_observed: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// RIPR-SPEC-0351: the owner `&mut` parameter whose call-site local the
    /// assertion reads (`format(&mut s, ..); assert_eq!(s, ..)`), or `None`.
    pub(in crate::analysis) out_parameter_read:
        &'a dyn Fn(&TestSummary, &OracleFact) -> Option<String>,
    /// RIPR-SPEC-0228 getter credit: whether the owner type's method
    /// `(type, getter, field)` returns that field path itself
    /// (`builder_override::getter_plainly_reads`). Only a verified getter
    /// lets a read through a method confirm a field-path collection write.
    pub(in crate::analysis) getter_reads_field: &'a dyn Fn(&str, &str, &str) -> bool,
    /// RIPR-SPEC-0228 keyed getter credit: whether the owner type's method
    /// `(type, getter, field)` looks its one argument up in that field path
    /// (`builder_override::getter_plainly_reads_key`).
    /// `Some` carries what the getter returns for a missing key.
    pub(in crate::analysis) getter_reads_key: &'a dyn Fn(&str, &str, &str) -> Option<KeyedFallback>,
    /// The owner's call parameters in order, receiver excluded; a
    /// destructured parameter is an empty name. A keyed read confirms a
    /// map insert only through the argument the insert's key comes from.
    pub(in crate::analysis) owner_argument_names: &'a [String],
    /// Whether the owner declares a return type. A bare call to such an
    /// owner (`s.place("A", 0);`) may have returned before its insert, so
    /// only a call whose result is consumed confirms a keyed read.
    pub(in crate::analysis) owner_returns_value: bool,
    /// #14562: the owner's source line at a predicate or field_construction
    /// probe (`big: n >= 10,`), set only when the owner returns a plain named
    /// record it builds (`owner_returns_record`); `None` otherwise.
    pub(in crate::analysis) record_field_line: Option<RecordFieldLine<'a>>,
    /// #8051: whether the owner body before the changed expression may
    /// leave early (`if self.locked { return; }`, `?`, a panicking call),
    /// including a guard sharing the changed line. Only then can a test
    /// that expects the written collection empty have skipped the changed
    /// push.
    pub(in crate::analysis) owner_may_exit_before_probe: bool,
    /// RIPR-SPEC-0228 keyed reads: whether `(type, ctor, field)`, the
    /// constructor a test builds its binding with, leaves that map field
    /// empty (`builder_override::constructor_starts_empty`).
    pub(in crate::analysis) constructor_starts_empty: &'a dyn Fn(&str, &str, &str) -> bool,
    /// RIPR-SPEC-0228 keyed reads: for `(type, method, field, expected)`, a
    /// call the test makes on its binding before the owner call, how it
    /// writes that map field when it can never store the expected literal
    /// itself, else `None` (`builder_override::method_cannot_store`).
    pub(in crate::analysis) call_cannot_store:
        &'a dyn Fn(&str, &str, &str, &str) -> Option<EarlierWrite>,
    /// #6991 / #7120: exact-equality `.any()` membership over a captured
    /// `log::` sink the test installs before calling the owner.
    pub(in crate::analysis) captured_log_exact_membership_confirms:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
}

#[cfg(test)]
fn reveal_evidence(
    probe: &Probe,
    related_tests: &[(&TestSummary, RelationReason)],
) -> (StageEvidence, StageEvidence, Vec<RelatedTest>) {
    reveal_evidence_with_test_answers(probe, related_tests, &|_, _| false, &|_, _, _| false)
}

#[cfg(test)]
fn reveal_evidence_with_value_identity(
    probe: &Probe,
    related_tests: &[(&TestSummary, RelationReason)],
    identity: &dyn Fn(&TestSummary, &OracleFact) -> bool,
) -> (StageEvidence, StageEvidence, Vec<RelatedTest>) {
    reveal_evidence_with_test_answers(probe, related_tests, identity, &|_, _, _| false)
}

/// [`reveal_evidence`] with the #15476 closed-constant callee answer under
/// the test's control.
#[cfg(test)]
fn reveal_evidence_closed_constant(
    probe: &Probe,
    related_tests: &[(&TestSummary, RelationReason)],
    closed_constant_call: &dyn Fn(&TestSummary, &OracleFact, &str) -> bool,
) -> (StageEvidence, StageEvidence, Vec<RelatedTest>) {
    reveal_evidence_with_test_answers(probe, related_tests, &|_, _| false, closed_constant_call)
}

#[cfg(test)]
fn reveal_evidence_with_test_answers(
    probe: &Probe,
    related_tests: &[(&TestSummary, RelationReason)],
    identity: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    closed_constant_call: &dyn Fn(&TestSummary, &OracleFact, &str) -> bool,
) -> (StageEvidence, StageEvidence, Vec<RelatedTest>) {
    let (observe, discriminate, related, _) = reveal_evidence_with_expression(
        probe,
        &probe.expression,
        related_tests,
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            primitive_bool_projected_result_identity: &|_, _| false,
            owner_return_pin: &|_, _| false,
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            proximity_may_reach_owner: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            closed_constant_call,
            owner_parameters: &[],
            expected_reaches_owner: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| true,
            effect_observer_identity: &|_, _| false,
            value_observer_identity: identity,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            successful_push_call: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
        },
        None,
    );
    (observe, discriminate, related)
}

/// [`reveal_evidence`] with the #8051 early-exit flag under the test's
/// control, reporting the first related row's oracle strength.
#[cfg(test)]
fn reveal_evidence_with_exit(
    probe: &Probe,
    test: &TestSummary,
    owner_may_exit_before_probe: bool,
) -> (StageEvidence, OracleStrength) {
    let (_, discriminate, related, _) = reveal_evidence_with_expression(
        probe,
        &probe.expression,
        &[(test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            recording_double_observed: &|_, _| false,
            assertion_has_known_implicit_observer: &|_, _| None,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            primitive_bool_projected_result_identity: &|_, _| false,
            owner_return_pin: &|_, _| false,
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            assertion_admitted: &|_, _| true,
            sibling_exclusion_admitted: &|_, _| true,
            proximity_may_reach_owner: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            owner_parameters: &[],
            expected_reaches_owner: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| true,
            effect_observer_identity: &|_, _| false,
            value_observer_identity: &|_, _| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            successful_push_call: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
        },
        None,
    );
    let strength = related
        .first()
        .map_or(OracleStrength::None, |row| row.oracle_strength.clone());
    (discriminate, strength)
}

/// [`reveal_evidence`] with the production `proximity_may_reach_owner`
/// answer under the test's control (#9167).
#[cfg(test)]
fn reveal_evidence_proximity_reach(
    probe: &Probe,
    related_tests: &[(&TestSummary, RelationReason)],
    proximity_may_reach_owner: &dyn Fn(&TestSummary) -> bool,
) -> (StageEvidence, StageEvidence, Vec<RelatedTest>) {
    reveal_evidence_proximity_reach_pinning(
        probe,
        related_tests,
        proximity_may_reach_owner,
        &|_, _| false,
    )
}

/// [`reveal_evidence_proximity_reach`] with the `assertion_pins_other_function`
/// answer under the test's control (#11552).
#[cfg(test)]
fn reveal_evidence_proximity_reach_pinning(
    probe: &Probe,
    related_tests: &[(&TestSummary, RelationReason)],
    proximity_may_reach_owner: &dyn Fn(&TestSummary) -> bool,
    assertion_pins_other_function: &dyn Fn(&TestSummary, &OracleFact) -> bool,
) -> (StageEvidence, StageEvidence, Vec<RelatedTest>) {
    let (observe, discriminate, related, _) = reveal_evidence_with_expression(
        probe,
        &probe.expression,
        related_tests,
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            primitive_bool_projected_result_identity: &|_, _| false,
            owner_return_pin: &|_, _| false,
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            proximity_may_reach_owner,
            assertion_pins_other_function,
            closed_constant_call: &|_, _, _| false,
            owner_parameters: &[],
            expected_reaches_owner: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| true,
            effect_observer_identity: &|_, _| false,
            value_observer_identity: &|_, _| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            successful_push_call: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            getter_reads_field: &|_, _, _| false,
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            out_parameter_read: &|_, _| None,
        },
        None,
    );
    (observe, discriminate, related)
}

#[cfg(test)]
#[allow(
    clippy::too_many_arguments,
    reason = "reveal's grouped inputs plus the optional RIPR-SPEC-0229 arm selector"
)]
fn reveal_evidence_with_expression(
    probe: &Probe,
    analysis_expression: &str,
    related_tests: &[(&TestSummary, RelationReason)],
    owner_local_bindings: &[String],
    same_name_import_defeats: &dyn Fn(&TestSummary, &str) -> bool,
    cross_package_name_defeats: &dyn Fn(&TestSummary, &str) -> bool,
    return_admission: &ReturnOracleAdmission<'_>,
    arm_selector: Option<&ArmSelector>,
) -> (StageEvidence, StageEvidence, Vec<RelatedTest>, usize) {
    let outcome = reveal_outcome(
        probe,
        analysis_expression,
        related_tests,
        owner_local_bindings,
        same_name_import_defeats,
        cross_package_name_defeats,
        return_admission,
        arm_selector,
        None,
        &|_| false,
    );
    (
        outcome.observe,
        outcome.discriminate,
        outcome.related,
        outcome.related_total,
    )
}

/// The reveal stages plus whether the owner pin was credited.
pub(in crate::analysis) struct RevealOutcome {
    pub(in crate::analysis) observe: StageEvidence,
    pub(in crate::analysis) discriminate: StageEvidence,
    pub(in crate::analysis) related: Vec<RelatedTest>,
    pub(in crate::analysis) related_total: usize,
    /// Complete admitted assertion rows, before the display window drops any.
    /// This licenses only a named macro limitation, never oracle credit.
    pub(in crate::analysis) complete_proximity_oracles_only: bool,
    pub(in crate::analysis) direct_rows: Vec<RelatedTest>,
    /// #6692: an assertion credited to this probe pinned the owner's
    /// return value through `ReturnOracleAdmission::owner_return_pin`
    /// after every reveal gate (name-only relations next to a
    /// reach-bearing test, foreign same-name imports, cross-package
    /// same-name definitions, the exact error variant).
    pub(in crate::analysis) owner_pin_credited: bool,
    /// #9766: a credited assertion passed the fixture-receiver owner gate
    /// itself (see `ReturnOracleAdmission::fixture_receiver_pin`).
    pub(in crate::analysis) fixture_receiver_credited: bool,
    /// #12110: a credited assertion pinned the variant the change removed on
    /// an owner call selecting the changed arm, so the new variant's missing
    /// exact assertion no longer stands for this probe.
    pub(in crate::analysis) removed_variant_pin_credited: bool,
}

/// Summaries of the `no` observe/discriminate stages when no related test
/// exists. They rest on "no reachable test", so a finding whose reach later
/// becomes unknown (proc-macro code, #8999) replaces them.
pub(in crate::analysis) const NO_REACHABLE_TEST_OBSERVE_SUMMARY: &str =
    "No reachable test oracle found";
pub(in crate::analysis) const NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY: &str =
    "No assertion can discriminate the changed behavior without a reachable test";

#[allow(
    clippy::too_many_arguments,
    reason = "reveal's grouped inputs plus the optional RIPR-SPEC-0229 arm selector"
)]
pub(in crate::analysis) fn reveal_outcome(
    probe: &Probe,
    analysis_expression: &str,
    related_tests: &[(&TestSummary, RelationReason)],
    owner_local_bindings: &[String],
    same_name_import_defeats: &dyn Fn(&TestSummary, &str) -> bool,
    cross_package_name_defeats: &dyn Fn(&TestSummary, &str) -> bool,
    return_admission: &ReturnOracleAdmission<'_>,
    arm_selector: Option<&ArmSelector>,
    diff_touched: Option<&super::DiffTouchedTests>,
    calls_owner_caller: &dyn Fn(&TestSummary) -> bool,
) -> RevealOutcome {
    if related_tests.is_empty() {
        return RevealOutcome {
            observe: StageEvidence::new(
                StageState::No,
                Confidence::Medium,
                NO_REACHABLE_TEST_OBSERVE_SUMMARY,
            ),
            discriminate: StageEvidence::new(
                StageState::No,
                Confidence::Medium,
                NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY,
            ),
            related: Vec::new(),
            related_total: 0,
            complete_proximity_oracles_only: false,
            direct_rows: Vec::new(),
            owner_pin_credited: false,
            fixture_receiver_credited: false,
            removed_variant_pin_credited: false,
        };
    }

    let analysis = analyze_related_assertions(
        probe,
        analysis_expression,
        related_tests,
        owner_local_bindings,
        same_name_import_defeats,
        cross_package_name_defeats,
        return_admission,
        arm_selector,
    );
    let complete_proximity_oracles_only = only_proximity_oracles(&analysis.related);
    let owner_calls = owner_call_demoted_rows(probe, related_tests);
    let near_owner = near_owner_rows(probe, related_tests, calls_owner_caller);
    let (related, related_tests_total, direct_rows) = finalize_related_tests_with_direct_rows(
        analysis.related,
        diff_touched,
        &owner_calls,
        &near_owner,
    );
    let observe = build_observe_evidence(analysis.matched_any, analysis.refused_context);
    let mut discriminate = if analysis.refused_context && !analysis.matched_any {
        StageEvidence::new(
            StageState::No,
            Confidence::Medium,
            ASSERTION_CONTEXT_UNESTABLISHED_DISCRIMINATE_SUMMARY,
        )
    } else if needs_token_confirmation(&probe.family)
        && analysis.matched_any
        && !analysis.observation_unverified
        && !analysis.strongest_observation_confirmed
    {
        StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            "Strongest oracle does not confirm observation of the changed expression; a weaker assertion cannot supply its confirmation (oracle_confirmation_mixed)",
        )
    } else if analysis.observation_unverified && analysis.override_defeated {
        StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            BUILDER_OVERRIDE_UNOBSERVED_SUMMARY,
        )
    } else if analysis.observation_unverified && analysis.proximity_confirmation_withheld {
        // The generic unconfirmed summary says no assertion text references
        // the arm, which is false when a same-file test names its variant.
        StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            if matches!(probe.family, ProbeFamily::MatchArm) {
                PROXIMITY_CONFIRMATION_WITHHELD
            } else {
                PROXIMITY_VARIANT_CONFIRMATION_WITHHELD
            },
        )
    } else if analysis.strongest_owner_value_masked {
        StageEvidence::new(StageState::Weak, Confidence::Medium, OWNER_VALUE_MASKED)
    } else {
        build_discriminate_evidence(
            &analysis.strongest,
            &analysis.strongest_kind,
            &probe.family,
            analysis.observation_unverified,
            analysis.strongest_proximity_only,
        )
    };

    // #12010: proximity and token coincidence cannot supply the identity of
    // the strongest oracle. Keep identity on that same assertion alongside
    // strength and confirmation; independent witnesses cannot be combined.
    if discriminate.state == StageState::Yes && !analysis.strongest_identity {
        let linkage = analysis
            .strongest_reason
            .map_or("unknown", RelationReason::as_str);
        discriminate = StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            format!(
                "Discriminator uncredited: strongest oracle reaches only through {linkage} linkage without sink-level evidence (identity_unresolved)"
            ),
        );
    }

    RevealOutcome {
        observe,
        discriminate,
        related,
        related_total: related_tests_total,
        complete_proximity_oracles_only,
        direct_rows,
        owner_pin_credited: analysis.owner_pin_credited,
        fixture_receiver_credited: analysis.fixture_receiver_credited,
        removed_variant_pin_credited: analysis.removed_variant_pin_credited,
    }
}

/// Discriminator summary for a struct literal (or one of its fields) whose
/// read field the test overwrote on the owner's result before asserting on
/// it (RIPR-SPEC-0040 builder override, #6613). Keeps the
/// `(observation_unverified)` token downstream consumers key on.
const BUILDER_OVERRIDE_UNOBSERVED_SUMMARY: &str = "Discriminator unconfirmed: the related test overwrites the changed field on the owner's result before asserting on it, so no assertion observes this probe's changed value (observation_unverified)";

const PROXIMITY_CONFIRMATION_WITHHELD: &str = "Discriminator unconfirmed: no assertion in a test that calls or otherwise reaches this function names the changed arm; a test that only shares its file or module, and calls nothing that reaches the function, cannot confirm the arm (observation_unverified)";

/// #14206: the wording when the best related assertion calls the changed
/// function but its compared value does not carry the call's result.
const OWNER_VALUE_MASKED: &str = "Discriminator unconfirmed: the related assertion calls the changed function but discards or masks the call's value before comparing, so it cannot tell the changed behavior apart (observation_unverified)";

const PROXIMITY_VARIANT_CONFIRMATION_WITHHELD: &str = "Discriminator unconfirmed: no assertion in a test that calls or otherwise reaches this function names the changed error variant; a test that only shares its file or module pins that variant on another function's result (observation_unverified)";

struct RevealAssertionAnalysis {
    related: Vec<RelatedTest>,
    strongest: OracleStrength,
    strongest_kind: OracleKind,
    /// The assertion supplying `strongest_kind` sits in a test related only by
    /// file or module proximity (#9122), so its kind is not a claim about the
    /// assertion that observes the changed behavior.
    strongest_proximity_only: bool,
    /// Confirmation belongs to the assertion supplying the selected oracle
    /// strength. A weaker token match must not upgrade an unrelated exact
    /// oracle, even when both assertions are in the same related test.
    strongest_observation_confirmed: bool,
    /// Identity belongs to the selected assertion, never a separate weaker row.
    strongest_identity: bool,
    strongest_reason: Option<RelationReason>,
    matched_any: bool,
    /// #6692: some credited assertion pinned the owner's return value.
    owner_pin_credited: bool,
    /// #12110: some credited assertion pinned the removed variant.
    removed_variant_pin_credited: bool,
    /// #9766: some credited assertion passed the fixture-receiver gate itself.
    fixture_receiver_credited: bool,
    refused_context: bool,
    /// True when a test related only by file or module matched an assertion
    /// but could not confirm a match arm, because another related test reaches
    /// the owner (#6297).
    proximity_confirmation_withheld: bool,
    /// #14206: the selected oracle is an assertion that calls the owner and
    /// discards or masks the call's value before comparing.
    strongest_owner_value_masked: bool,
    /// True when a matched assertion's only confirming tokens were struct
    /// fields the test overwrote on the owner's result before reading them
    /// (`builder_override`, #6613). Names the downgrade only; the class is
    /// decided by `observation_unverified`.
    override_defeated: bool,
    /// True when this probe's family requires a `token_match` to confirm that
    /// an assertion actually references the specific changed sub-expression, and
    /// no such match has fired yet.
    ///
    /// Applies to: `MatchArm`, `ReturnValue`, `FieldConstruction`, `SideEffect`,
    /// `CallDeletion`, `ErrorPath`. For each of these families, the broad
    /// `family_match` or `assertion_count == 1` matcher alone is insufficient:
    /// it tells us an oracle of the right shape exists in a reachable test, but
    /// cannot confirm it observes *this particular* changed expression (vs. a
    /// sibling, an unrelated field, or a different call site).
    ///
    /// Confirmation differs by family:
    /// - **Value** families (MatchArm, ReturnValue, FieldConstruction,
    ///   ErrorPath): the only static signal of specificity is a `token_match` —
    ///   an assertion whose text contains an identifier token from the probe
    ///   expression. For probes whose changed expression constructs an exact
    ///   error variant, `assertion_matches_probe_detail`'s
    ///   `ExactErrorVariant` fast-path returns `has_token_match=true` only when
    ///   the assertion text contains that specific variant token (RIPR-SPEC-0106,
    ///   Part B), so a genuine variant-pinning oracle clears this guard. A sibling
    ///   variant, a broad `is_err()`, or a non-variant exact-value oracle does not.
    /// - **Effect** families (SideEffect, CallDeletion): the canonical observer
    ///   is a mock/expectation/snapshot that kind-matches the seam without
    ///   sharing a token, so a genuine effect observer (`effect_observer_confirms`)
    ///   confirms in addition to `token_match`.
    ///
    /// Cleared as soon as a confirming assertion fires.
    observation_unverified: bool,
}

/// Returns true for families where an assertion must specifically reference the
/// changed sub-expression to confirm observation. For **value** families
/// (MatchArm, ReturnValue, FieldConstruction, ErrorPath) the only static
/// confirmation signal is a `token_match`. For probes whose changed expression
/// constructs an exact error variant, a genuine variant-pinning oracle
/// (`ExactErrorVariant` whose text contains that specific variant token) sets
/// `has_token_match=true` in `assertion_matches_probe_detail` (RIPR-SPEC-0106,
/// Part B), clearing this guard. A broad `is_err()` or an exact-value oracle on
/// a sibling result does not. For **effect** families (SideEffect,
/// CallDeletion) the legitimate observer is often a mock/expectation that
/// **kind-matches the seam** without sharing any probe token; for those, a
/// seam-kind match also confirms observation (see `effect_observer_confirms`).
fn needs_token_confirmation(family: &ProbeFamily) -> bool {
    matches!(
        family,
        ProbeFamily::MatchArm
            | ProbeFamily::ReturnValue
            | ProbeFamily::FieldConstruction
            | ProbeFamily::SideEffect
            | ProbeFamily::CallDeletion
            | ProbeFamily::ErrorPath
    )
}

/// Returns true for the **effect** families (SideEffect, CallDeletion) whose
/// changed behavior is a side effect or outbound call. For these, the canonical
/// observer is a mock/expectation that kind-matches the seam rather than a
/// value assertion that names a token from the changed expression. A genuine
/// effect observer therefore confirms observation even without a `token_match`.
fn is_effect_family(family: &ProbeFamily) -> bool {
    matches!(family, ProbeFamily::SideEffect | ProbeFamily::CallDeletion)
}

fn effect_target_tokens(expression: &str) -> Vec<String> {
    let target_end = expression.find(['(', '=']).unwrap_or(expression.len());
    extract_identifier_tokens(&expression[..target_end])
}

/// Returns true when `assertion` is a genuine **effect observer** that
/// kind-matches an effect seam: a mock/expectation, a snapshot, or a
/// whole-object equality capturing the resulting state. This is intentionally
/// narrower than `oracle_matches_family` for effect families — it excludes the
/// broad assertion-or-expectation text shape, so a plain non-observing assertion
/// (e.g. `assert!(result)`) does
/// **not** clear `observation_unverified`. Only a real expectation/snapshot
/// observer does.
fn effect_observer_confirms(assertion: &OracleFact) -> bool {
    matches!(
        assertion.kind,
        OracleKind::MockExpectation | OracleKind::Snapshot | OracleKind::WholeObjectEquality
    )
}

fn collection_observer_confirms(
    expression: &str,
    count_reads: bool,
    test: &TestSummary,
    assertion: &OracleFact,
) -> bool {
    let Some(receiver) = direct_collection_mutation_receiver(expression) else {
        return false;
    };
    assertion_observes_direct_collection_in_test_for_probe(
        &assertion.text,
        receiver,
        &test.body,
        count_reads,
    )
}

/// RIPR-SPEC-0228: whether `assertion` observes the field collection `path`
/// that the owner writes (`self.log.push(..)`). One compared side must read
/// that field from the binding the test called the owner on, after that
/// call (`inv.log`, `inv.log.len()`), or read it through a method whose body
/// returns that field (`inv.history()` with
/// `fn history(&self) -> &[Event] { &self.log }`). A shared name is not a
/// read: `inv.log()` returning another field does not confirm.
#[allow(
    clippy::too_many_arguments,
    reason = "the field-collection observer groups the write identity (path, append, insert key) with the test and assertion it judges"
)]
fn field_collection_observer_confirms(
    path: &str,
    count_reads: bool,
    append_write: bool,
    insert_key_index: Option<usize>,
    owner: Option<OwnerCall<'_>>,
    test: &TestSummary,
    assertion: &OracleFact,
    getter_reads_field: &dyn Fn(&str, &str, &str) -> bool,
) -> bool {
    let Some(owner) = owner else {
        return false;
    };
    // A `#[should_panic]` test passes when the values differ (#7976).
    if test_is_should_panic(test) {
        return false;
    }
    let plain_reads = assertion_field_collection_reads(&assertion.text, path, false, append_write);
    let reads = assertion_field_collection_reads(&assertion.text, path, count_reads, append_write);
    // #7135: `assert_eq!(c.items, d.items)` after both `c.add(..)` and
    // `d.add(..)` compares two values the owner wrote, so a wrong owner
    // moves both sides together. Two bindings that each ran the owner
    // before the read observe nothing independent.
    // Only equivalent histories are refused (same construction and same
    // driving statements, arguments included). Differing arguments, call
    // counts or seeding make the sides diverge when the owner changes, so
    // the comparison can notice.
    let mut owner_fed: std::collections::BTreeMap<&str, Option<&str>> =
        std::collections::BTreeMap::new();
    for read in &reads {
        if owner_call_reaches_read_unrewritten(
            test,
            &read.binding,
            owner.name(),
            assertion.line,
            read.getter.as_deref(),
            path,
            owner.impl_type(),
        ) && read.getter.as_deref().is_none_or(|getter| {
            owner
                .impl_type()
                .is_some_and(|impl_type| getter_reads_field(impl_type, getter, path))
        }) {
            owner_fed
                .entry(read.binding.as_str())
                .or_insert(read.getter.as_deref());
        }
    }
    // A compared side built by chaining the owner (`let d = Bag::new().add(20)`)
    // is owner-fed too, but its history is not comparable statement by
    // statement: refuse rather than credit a side the owner may have written.
    let chain_built = reads.iter().any(|read| {
        !owner_fed.contains_key(read.binding.as_str())
            && binding_built_through_owner(test, &read.binding, owner.name(), assertion.line)
    });
    if !owner_fed.is_empty() && chain_built {
        return false;
    }
    if owner_fed.len() > 1 && equivalent_owner_histories(test, &owner_fed, path, assertion.line) {
        return false;
    }
    reads.into_iter().any(|read| {
        // #8204: a count-only read of a map the owner inserts into
        // cannot confirm deleting that insert when the test may
        // already hold the inserted key: overwriting it leaves the
        // count unchanged.
        let count_only = !plain_reads.contains(&read);
        !(count_only
            && insert_key_index.is_some_and(|index| {
                insert_count_may_overwrite(test, owner, &read.binding, path, index, assertion.line)
            }))
            && owner_call_reaches_read_unrewritten(
                test,
                &read.binding,
                owner.name(),
                assertion.line,
                read.getter.as_deref(),
                path,
                owner.impl_type(),
            )
            && read.getter.as_deref().is_none_or(|getter| {
                owner
                    .impl_type()
                    .is_some_and(|impl_type| getter_reads_field(impl_type, getter, path))
            })
    })
}

/// `code` without plain reads of a sibling field of `binding` (`c.tag`,
/// `c.tag.len()`, `c.tag == 1`): they neither seed nor drive the collection
/// under test, so they are not part of its history. Method calls on the
/// sibling and anything that could write it stay in the code.
fn strip_sibling_field_reads(code: &str, binding: &str, path: &str) -> String {
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut out = String::new();
    let mut last = 0;
    for (at, _) in code.match_indices(binding) {
        let end = at + binding.len();
        if at < last
            || code[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| ident(ch) || ch == '.')
        {
            continue;
        }
        let Some(after) = code[end..].strip_prefix('.') else {
            continue;
        };
        // `&mut c.tag` / `ref mut c.tag` is a write-capable place.
        if code[..at].trim_end().ends_with("mut") {
            continue;
        }
        let field_len = after.find(|ch: char| !ident(ch)).unwrap_or(after.len());
        let field = &after[..field_len];
        if field.is_empty() || field == path {
            continue;
        }
        let rest = after[field_len..].trim_start();
        let read = rest.is_empty()
            || rest.starts_with([')', ',', ']'])
            || rest.starts_with(".len(")
            || rest.starts_with(".is_empty(")
            || rest.starts_with("==")
            || rest.starts_with("!=");
        if read {
            out.push_str(&code[last..at]);
            last = end + 1 + field_len;
        }
    }
    out.push_str(&code[last..]);
    out
}

/// `code` without whitespace around `.`, so spaced and tight spellings of one
/// field access compare equal.
fn tighten_dots(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len());
    for (at, &ch) in chars.iter().enumerate() {
        if ch.is_whitespace() {
            let prev = chars[..at].iter().rev().find(|c| !c.is_whitespace());
            let next = chars[at..].iter().find(|c| !c.is_whitespace());
            if prev == Some(&'.') || next == Some(&'.') {
                continue;
            }
        }
        out.push(ch);
    }
    out
}

/// Byte offset where the history window for a read on `read_line` ends: the
/// `assert` on that line, so a statement earlier on the same line still counts
/// (`d.items.clear(); assert_eq!(..)`), as the unrewritten-read guard does.
fn read_window_end(masked: &str, start_line: usize, read_line: usize) -> usize {
    let skipped = read_line.saturating_sub(start_line);
    let line_start: usize = masked
        .split_inclusive('\n')
        .take(skipped)
        .map(str::len)
        .sum();
    masked
        .get(line_start..)
        .and_then(|rest| rest.lines().next())
        .and_then(|line| line.rfind("assert"))
        .map_or(line_start, |found| line_start + found)
}

/// #7135: whether every binding in `bindings` was built and driven the same
/// way before the read at `read_line`, so a wrong owner moves every compared
/// side together. The history of a binding is its constructor and, in order,
/// each statement that uses it other than as a read of the collection under
/// test (`let _ = c.items.len()` is not setup), with the binding's own name
/// abstracted. Different arguments, call counts, seeding or constructors make
/// the histories differ. A constructor that cannot be found, or that names
/// another compared binding (`let d = c.clone()`), is treated as equivalent:
/// no independence is established.
fn equivalent_owner_histories(
    test: &TestSummary,
    bindings: &std::collections::BTreeMap<&str, Option<&str>>,
    path: &str,
    read_line: usize,
) -> bool {
    let masked = mask_comments_and_strings(&test.body);
    let offset = read_window_end(&masked, test.start_line, read_line);
    let (Some(before_masked), Some(before)) = (masked.get(..offset), test.body.get(..offset))
    else {
        return true;
    };
    let mut statements = Vec::new();
    let mut start = 0;
    for (at, ch) in before_masked.char_indices() {
        if matches!(ch, ';' | '{' | '}') {
            statements.push((start, at));
            start = at + 1;
        }
    }
    statements.push((start, before_masked.len()));
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mentions = |text: &str, name: &str| {
        text.match_indices(name).any(|(at, found)| {
            !text[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| ident(ch) || ch == '.')
                && !text[at + found.len()..].starts_with(ident)
        })
    };
    let abstracted = |text: &str, name: &str| {
        let mut out = String::new();
        let mut last = 0;
        for (at, found) in text.match_indices(name) {
            let end = at + found.len();
            if !text[..at].chars().next_back().is_some_and(ident) && !text[end..].starts_with(ident)
            {
                out.push_str(&text[last..at]);
                out.push('$');
                last = end;
            }
        }
        out.push_str(&text[last..]);
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let mut histories: Vec<Vec<String>> = Vec::new();
    for (binding, getter) in bindings {
        let mut history = Vec::new();
        let mut constructed = false;
        // Block conditions (`if f1 {`) are deliberately not part of the
        // history: two conditions cannot be shown to diverge from their text
        // (`if ready` against `if ready == true`), so a pair that matches
        // except for its guards stays refused.
        for &(from, to) in &statements {
            let (Some(code), Some(text)) = (before_masked.get(from..to), before.get(from..to))
            else {
                return true;
            };
            // `c . items.len()` is the same field access as `c.items.len()`.
            let (code, text) = (tighten_dots(code), tighten_dots(text));
            let (code, text) = (code.as_str(), text.as_str());
            let trimmed = code.trim_start();
            let declared = trimmed
                .strip_prefix("let ")
                .map(|rest| rest.trim_start())
                .map(|rest| rest.strip_prefix("mut ").map_or(rest, str::trim_start))
                .is_some_and(|rest| {
                    rest.strip_prefix(binding)
                        .is_some_and(|after| !after.starts_with(ident))
                });
            let mut entry = None;
            if declared {
                let Some((_, rhs)) = text.split_once('=') else {
                    return true;
                };
                if bindings
                    .keys()
                    .any(|other| other != binding && mentions(rhs, other))
                {
                    return true;
                }
                constructed = true;
                entry = Some(format!("let {}", abstracted(rhs, binding)));
            } else if mentions(code, binding) && {
                let stripped = strip_sibling_field_reads(code, binding, path);
                !only_field_reads_between(&stripped, 0, stripped.len(), binding, *getter, path)
            } {
                entry = Some(abstracted(text, binding));
            }
            if let Some(entry) = entry {
                history.push(entry);
            }
        }
        if !constructed {
            return true;
        }
        histories.push(history);
    }
    histories.windows(2).all(|pair| pair[0] == pair[1])
}

/// #7135: whether `binding` is declared with a right-hand side that calls the
/// owner `method` (`let d = Bag::new().add(20);`), so the owner wrote it
/// without a bare `binding.method(..)` statement.
fn binding_built_through_owner(
    test: &TestSummary,
    binding: &str,
    method: &str,
    read_line: usize,
) -> bool {
    let masked = mask_comments_and_strings(&test.body);
    let end = read_window_end(&masked, test.start_line, read_line);
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let call = format!(".{method}(");
    // Only the declaration live at the read counts: a later `let` is not
    // evidence about it, and a shadowing `let` replaces an earlier one.
    masked
        .get(..end)
        .unwrap_or_default()
        .match_indices("let ")
        .filter_map(|(at, keyword)| {
            if masked[..at].chars().next_back().is_some_and(ident) {
                return None;
            }
            let rest = masked[at + keyword.len()..].trim_start();
            let rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
            let after = rest.strip_prefix(binding)?;
            if after.starts_with(ident) {
                return None;
            }
            Some(
                after
                    .split(';')
                    .next()
                    .is_some_and(|stmt| stmt.contains(&call)),
            )
        })
        .last()
        .unwrap_or(false)
}

/// #8204: whether the test may already hold, in `binding.path`, the key an
/// accepted owner call passes at argument `key_index`, so the owner's
/// insert only overwrites it and a count of the map cannot notice the
/// insert being deleted. Positive evidence only: a direct
/// `binding.path.insert(key, ..)` before the owner call with a matching
/// key (literal keys compared by value, anything else by spelling), or a
/// `binding.path = ..` seeding assignment whose right-hand side names the
/// literal key. Any other setup keeps the count credit: no seeding
/// evidence means the insert may be the entry that makes the count.
fn insert_count_may_overwrite(
    test: &TestSummary,
    owner: OwnerCall<'_>,
    binding: &str,
    path: &str,
    key_index: usize,
    read_line: usize,
) -> bool {
    let masked = mask_comments_and_strings(&test.body);
    let normalize = |text: &str| normalize_insert_key(text);
    let call_name = format!("{binding}.{}", owner.name());
    let seed_name = format!("{binding}.{path}.insert");
    owner_calls_before_read(
        &test.body,
        test.start_line,
        binding,
        owner.name(),
        read_line,
        owner.impl_type(),
    )
    .into_iter()
    .any(|at| {
        let Some(key) = test
            .body
            .get(at..)
            .and_then(|text| super::activation::call_arguments(text, &call_name))
            .and_then(|args| args.get(key_index).map(|arg| normalize(arg)))
        else {
            return false;
        };
        masked[..at]
            .match_indices(&format!("{seed_name}("))
            .any(|(seed_at, _)| {
                test.body
                    .get(seed_at..)
                    .and_then(|text| super::activation::call_arguments(text, &seed_name))
                    .and_then(|args| args.first().map(|arg| normalize(arg)))
                    .is_some_and(|seed| insert_keys_match(&key, &seed))
            })
            || is_literal_key(&key)
                && masked[..at]
                    .match_indices(&format!("{binding}.{path}"))
                    .any(|(seed_at, needle)| {
                        // Only the right-hand side of this assignment
                        // statement can seed the map: bound the search at
                        // its terminating `;` and require the key in key
                        // position, so a later statement or a value-side
                        // mention of the literal cannot demote the count.
                        let Some(after) = masked.get(seed_at + needle.len()..at) else {
                            return false;
                        };
                        if after
                            .chars()
                            .next()
                            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
                        {
                            return false;
                        }
                        let Some(rhs) = after
                            .trim_start()
                            .strip_prefix('=')
                            .filter(|rest| !rest.starts_with('=') && !rest.starts_with('>'))
                        else {
                            return false;
                        };
                        // The masked text fixes the statement span (a `;`
                        // inside a string cannot end it early); the key
                        // itself is matched in the unmasked text.
                        let rhs_end = rhs.find(';').unwrap_or(rhs.len());
                        let rhs_start = at - rhs.len();
                        test.body
                            .get(rhs_start..rhs_start + rhs_end)
                            .is_some_and(|rhs| key_in_key_position(rhs, key.as_str()))
                    })
    })
}

/// Whether `rhs` (one assignment right-hand side) names `key` as a map key:
/// the literal appears where an entry key belongs, followed by `,`, `:`,
/// or `=>` and preceded by an opening bracket or the start. A literal in
/// value position (`from([("B", "A")])`) does not seed the key.
fn key_in_key_position(rhs: &str, key: &str) -> bool {
    rhs.match_indices(key).any(|(at, _)| {
        let before = rhs[..at].trim_end();
        let after = rhs[at + key.len()..].trim_start();
        (before.is_empty() || before.ends_with(['(', '[', '{', ',']))
            && (after.starts_with(',') || after.starts_with(':') || after.starts_with("=>"))
    })
}

/// An insert key as the value it names: owned-copy spellings of the same
/// key (`"A"`, `"A".to_string()`, `String::from("A")`, `sku.clone()`)
/// normalize to the copied value, so a seeded entry and the owner call
/// that overwrites it compare equal.
fn normalize_insert_key(text: &str) -> String {
    let mut value = text.trim();
    loop {
        let trimmed = value.trim().trim_start_matches('&').trim();
        let stripped = [".to_string()", ".to_owned()", ".into()", ".clone()"]
            .iter()
            .find_map(|suffix| trimmed.strip_suffix(suffix))
            .or_else(|| {
                ["String::from(", "str::to_string("]
                    .iter()
                    .find_map(|prefix| trimmed.strip_prefix(prefix))
                    .and_then(|inner| inner.strip_suffix(')'))
            });
        match stripped {
            Some(inner) => value = inner,
            None => return trimmed.to_string(),
        }
    }
}
/// Whether two insert keys name the same entry: literal keys compare by
/// value (`"A"` and `"A"` respelled), anything else by spelling, so the
/// same variable passed twice still matches.
fn insert_keys_match(key: &str, seed: &str) -> bool {
    match literals_equal(key, seed) {
        Some(equal) => equal,
        None => key == seed,
    }
}

/// Whether `test` is a `#[should_panic]` test, by attribute or by body text.
fn test_is_should_panic(test: &TestSummary) -> bool {
    test.attrs
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(test.body.as_str()))
        .any(|text| text.contains("should_panic"))
}

/// RIPR-SPEC-0228 rule 3 for argument-free field reads (#7976): whether some
/// accepted `binding.method(..)` call precedes the read on `read_line` with
/// no later mention of `binding` that may rewrite what the read sees. In
/// masked text between that call and the read, `binding` may appear only as
/// `binding.getter(..)` through the read's own getter, or as a read-only
/// access of the written field (`binding.path`, `binding.path.len()`, ...).
/// `o.add(3); o.reset_to(&[4]); assert_eq!(o.entries(), &[4])` credits
/// nothing: `reset_to` replaces what `add` stored.
fn owner_call_reaches_read_unrewritten(
    test: &TestSummary,
    binding: &str,
    method: &str,
    read_line: usize,
    getter: Option<&str>,
    path: &str,
    impl_type: Option<&str>,
) -> bool {
    let masked = mask_comments_and_strings(&test.body);
    let Some(skipped_lines) = read_line.checked_sub(test.start_line) else {
        return false;
    };
    let read_at = match skipped_lines {
        0 => 0,
        lines => match masked.match_indices('\n').nth(lines - 1) {
            Some((at, _)) => at + 1,
            None => return false,
        },
    };
    // The window also covers the part of the read line before the assertion
    // macro (`o.log.clear(); assert_eq!(..)`).
    let line_end = masked[read_at..]
        .find('\n')
        .map_or(masked.len(), |found| read_at + found);
    let read_end = masked[read_at..line_end]
        .rfind("assert")
        .map_or(line_end, |found| read_at + found);
    let call = format!("{binding}.{method}(");
    owner_calls_before_read(
        &test.body,
        test.start_line,
        binding,
        method,
        read_line,
        impl_type,
    )
    .into_iter()
    .any(|at| {
        // A bare call statement only: a chained or bound result
        // (`o.add(4).clear_log()`, `let r = o.add(4)`) may be `&mut Self`
        // and rewrite the field without naming `binding`. `.unwrap()`,
        // `.expect(..)` and `?` consume the result and are allowed.
        let statement_start = masked[..at].rfind([';', '{', '}']).map_or(0, |i| i + 1);
        masked[statement_start..at].trim().is_empty()
            && bare_call_end(&masked, at, call.len()).is_some_and(|end| {
                only_field_reads_between(&masked, end, read_end, binding, getter, path)
            })
    })
}

/// Whether the masked `code` between `from` and `to` mentions `binding`
/// only as a read of the collection under test: `binding.getter(..)` for the
/// read's own `getter`, or `binding.path` followed by a read-only method
/// (`len`, `is_empty`, `iter`, `first`, `last`, `get`, `contains`) or by no
/// method at all. Anything else (`o.reset_to(..)`, `&mut o`,
/// `o.log.clear()`, `o.log = ..`) may rewrite the field.
fn only_field_reads_between(
    code: &str,
    from: usize,
    to: usize,
    binding: &str,
    getter: Option<&str>,
    path: &str,
) -> bool {
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let Some(window) = code.get(from..to.max(from)) else {
        return false;
    };
    let getter_call = getter.map(|getter| format!(".{getter}("));
    let field = format!(".{path}");
    window.match_indices(binding).all(|(at, name)| {
        let after = &window[at + name.len()..];
        if window[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| ident(ch) || ch == '.')
            || after.starts_with(ident)
        {
            return true;
        }
        if getter_call
            .as_deref()
            .is_some_and(|read| after.starts_with(read))
        {
            return true;
        }
        let Some(rest) = after.strip_prefix(field.as_str()) else {
            return false;
        };
        if rest.starts_with(ident) {
            return false;
        }
        match rest.strip_prefix('.') {
            Some(method) => [
                "len(",
                "is_empty(",
                "iter(",
                "first(",
                "last(",
                "get(",
                "contains(",
            ]
            .iter()
            .any(|read| method.starts_with(read)),
            None => {
                // Allowlist what may follow a bare `binding.path`, and what
                // may precede it. Indexing, assignment, compound assignment,
                // `&mut` / `ref mut` borrows (possibly parenthesized) and
                // place-taking macros (`write!(o.log, ..)`) may rewrite it;
                // only a statement end, a comparison, a shared borrow or an
                // assertion argument is a read.
                let pre = window[..at].trim_end();
                let next = rest.trim_start();
                let shared_borrow = pre.ends_with('&') && !pre.ends_with("&&");
                let assert_argument = pre.strip_suffix('(').is_some_and(|before| {
                    before.trim_end().strip_suffix('!').is_some_and(|name| {
                        let name = name.rsplit(|ch: char| !ident(ch)).next().unwrap_or("");
                        name.starts_with("assert") || name.starts_with("debug_assert")
                    })
                });
                let compared = next.starts_with("==")
                    || next.starts_with("!=")
                    || ((next.starts_with('<') || next.starts_with('>'))
                        && !next.starts_with("<<")
                        && !next.starts_with(">>")
                        && !next.starts_with("<=")
                        && !next.starts_with(">="));
                !pre.ends_with("ref mut")
                    && !pre.ends_with("&mut")
                    && ((next.starts_with(';') && !pre.ends_with('='))
                        || compared
                        || ((shared_borrow || assert_argument)
                            && [",", ")", "}"].iter().any(|ok| next.starts_with(ok))))
            }
        }
    })
}

/// RIPR-SPEC-0228 keyed reads: whether `assertion` reads back the entry the
/// owner inserted into the field map `path` under its argument number
/// `key_index`. One compared side must be `binding.getter(key)` on the
/// binding the test called the owner on; `getter` must resolve to an
/// inherent method of the owner type that looks its argument up in `path`
/// (`getter_reads_key`); and an accepted owner call before the read must
/// pass `key` in that argument position. The `assert_eq!` must expect a
/// literal the getter cannot return for a missing key
/// ([`KeyedFallback::differs_from`]): `assert_eq!(s.count("A"), 0)` passes
/// whether or not `.unwrap_or(0)` found the insert. `inv.on_hand("A")`
/// after `inv.ship("A", 3)` reads the entry `self.stock.insert(sku, ..)`
/// wrote; `inv.on_hand("B")` does not.
fn keyed_field_read_confirms(
    path: &str,
    key_index: usize,
    owner: Option<OwnerCall<'_>>,
    test: &TestSummary,
    assertion: &OracleFact,
    return_admission: &ReturnOracleAdmission<'_>,
) -> bool {
    let Some(owner) = owner else {
        return false;
    };
    let Some(impl_type) = owner.impl_type() else {
        return false;
    };
    // A `#[should_panic]` test passes when the values differ.
    if test_is_should_panic(test) {
        return false;
    }
    assertion_keyed_getter_reads(&assertion.text)
        .into_iter()
        .any(|read| {
            (return_admission.getter_reads_key)(impl_type, &read.getter, path)
                .is_some_and(|fallback| fallback.differs_from(&read.expected))
                && owner_call_passes_key(
                    &test.body,
                    test.start_line,
                    assertion.line,
                    &KeyedCall {
                        binding: &read.binding,
                        method: owner.name(),
                        getter: &read.getter,
                        expected: &read.expected,
                        impl_type,
                        returns_value: return_admission.owner_returns_value,
                        index: key_index,
                        key: &read.key,
                        path,
                        starts_empty: return_admission.constructor_starts_empty,
                        cannot_store: return_admission.call_cannot_store,
                    },
                )
        })
}

/// Whether `body`, whose first line is file line `start_line`, calls
/// `binding.method(..)` on a line before `read_line` without rebinding
/// `binding` (`let binding = ..`) between that call and the read. Comments
/// and string contents never count as a call.
pub(in crate::analysis) fn owner_call_precedes_read(
    body: &str,
    start_line: usize,
    binding: &str,
    method: &str,
    read_line: usize,
    impl_type: Option<&str>,
) -> bool {
    !owner_calls_before_read(body, start_line, binding, method, read_line, impl_type).is_empty()
}

/// [`owner_call_precedes_read`], also accepting a binding whose latest `let`
/// initializer is the crate-qualified struct literal `own_crate::impl_type {
/// .. }` (#14407). `own_crate` is the root library name the caller has already
/// established the test may spell the owner's type through
/// (`related_tests::own_crate_qualifier`); `None` adds nothing.
pub(in crate::analysis) fn owner_call_precedes_read_in_crate(
    body: &str,
    start_line: usize,
    binding: &str,
    method: &str,
    read_line: usize,
    impl_type: Option<&str>,
    own_crate: Option<&str>,
) -> bool {
    owner_call_precedes_read(body, start_line, binding, method, read_line, impl_type)
        || impl_type.zip(own_crate).is_some_and(|(impl_type, krate)| {
            owner_calls_before_read(body, start_line, binding, method, read_line, None)
                .into_iter()
                .any(|at| {
                    body.get(..at).is_some_and(|prefix| {
                        super::related_tests::let_binding_is_crate_qualified_literal(
                            &mask_comments_and_strings(prefix),
                            binding,
                            krate,
                            impl_type,
                        )
                    })
                })
        })
}

/// Whether `binding` at byte `call_at` in `body` names the owner's impl type
/// (`let x: Inventory = ..`, `Inventory::new()`, ...). Fails closed when the
/// binding's type cannot be read from the prefix before the call (#7683).
fn owner_call_binding_matches_impl_type(
    body: &str,
    call_at: usize,
    binding: &str,
    impl_type: &str,
) -> bool {
    let Some(prefix) = body.get(..call_at) else {
        return false;
    };
    let prefix = mask_comments_and_strings(prefix);
    if super::related_tests::let_binding_mentions_type(&prefix, binding, impl_type) {
        return true;
    }
    match super::related_tests::let_binding_certain_type_head(&prefix, binding) {
        Some(head) => head == impl_type,
        None => owner_call_binding_init_names_impl_type(&prefix, binding, impl_type),
    }
}

/// Whether the binding's latest `let` initializer begins with `impl_type::`
/// (for example `Ledger::seeded()`), when no compact type head was read.
fn owner_call_binding_init_names_impl_type(body: &str, binding: &str, impl_type: &str) -> bool {
    let head = format!("{impl_type}::");
    owner_call_binding_let_initializer(body, binding)
        .is_some_and(|init| init.trim().starts_with(&head))
}

/// The initializer expression of the latest `let [mut] binding = ..` in `body`.
pub(in crate::analysis) fn owner_call_binding_let_initializer<'a>(
    body: &'a str,
    binding: &str,
) -> Option<&'a str> {
    if binding.is_empty() {
        return None;
    }
    let ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut last = None;
    let mut search = 0usize;
    while let Some(relative) = body[search..].find("let ") {
        let let_at = search + relative;
        let mut rest = body[let_at + 4..].trim_start();
        rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
        let Some(after) = rest.strip_prefix(binding) else {
            search = let_at + 1;
            continue;
        };
        if after.starts_with(ident) {
            search = let_at + 1;
            continue;
        }
        let stmt_end = rest
            .find(';')
            .map(|offset| let_at + 4 + (body[let_at + 4..].len() - rest.len()) + offset)
            .unwrap_or(body.len());
        let stmt = &body[let_at..stmt_end];
        if let Some(eq) = stmt.find('=') {
            last = Some(stmt[eq + 1..].trim());
        }
        search = let_at + 1;
    }
    last
}

/// Whether `binding.method(..)` ran before `read_line` but a rebinding or
/// shadow of `binding` happened before the read, so the read no longer sees
/// the call's receiver (#6579 review).
pub(in crate::analysis) fn owner_call_preceded_but_rebound_before_read(
    body: &str,
    start_line: usize,
    binding: &str,
    method: &str,
    read_line: usize,
) -> bool {
    !owner_call_sites_before_read(body, start_line, binding, method, read_line).is_empty()
        && owner_calls_before_read(body, start_line, binding, method, read_line, None).is_empty()
}

/// The offsets in `body` of the `binding.method(..)` calls that
/// [`owner_call_precedes_read`] accepts.
fn owner_calls_before_read(
    body: &str,
    start_line: usize,
    binding: &str,
    method: &str,
    read_line: usize,
    impl_type: Option<&str>,
) -> Vec<usize> {
    let context = OwnerCallRebindingContext::new(body, start_line, binding);
    context
        .sites_before_read(binding, method, read_line)
        .into_iter()
        .filter(|at| {
            !context
                .rebindings
                .iter()
                .any(|rebound| *rebound > *at && context.line_at(*rebound) <= read_line)
                && impl_type
                    .is_none_or(|ty| owner_call_binding_matches_impl_type(body, *at, binding, ty))
        })
        .collect()
}

/// Unconditional `binding.method(..)` call sites on lines before `read_line`.
fn owner_call_sites_before_read(
    body: &str,
    start_line: usize,
    binding: &str,
    method: &str,
    read_line: usize,
) -> Vec<usize> {
    OwnerCallRebindingContext::new(body, start_line, binding)
        .sites_before_read(binding, method, read_line)
}

struct OwnerCallRebindingContext {
    masked: String,
    start_line: usize,
    rebindings: Vec<usize>,
}

impl OwnerCallRebindingContext {
    fn new(body: &str, start_line: usize, binding: &str) -> Self {
        let masked = mask_comments_and_strings(body);
        let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
        let bound_at = |at: usize| {
            masked[..at]
                .chars()
                .next_back()
                .is_none_or(|before| !(ident(before) || before == '.'))
        };
        let name_ends = |at: usize| masked[at..].chars().next().is_none_or(|next| !ident(next));
        let mut rebindings: Vec<usize> = masked
            .match_indices("let ")
            .filter(|(at, _)| bound_at(*at))
            .filter_map(|(at, keyword)| {
                let rest = masked[at + keyword.len()..].trim_start();
                let rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
                let after = rest.strip_prefix(binding)?;
                let end = masked.len() - after.len();
                name_ends(end).then_some(at)
            })
            .collect();
        rebindings.extend(
            masked
                .match_indices(binding)
                .filter(|(at, name)| bound_at(*at) && name_ends(at + name.len()))
                .filter(|(at, name)| {
                    let rest = masked[at + name.len()..].trim_start();
                    rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>")
                })
                .map(|(at, _)| at),
        );
        Self {
            masked,
            start_line,
            rebindings,
        }
    }

    fn line_at(&self, at: usize) -> usize {
        self.start_line + self.masked[..at].matches('\n').count()
    }

    fn sites_before_read(&self, binding: &str, method: &str, read_line: usize) -> Vec<usize> {
        let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
        let bound_at = |at: usize| {
            self.masked[..at]
                .chars()
                .next_back()
                .is_none_or(|before| !(ident(before) || before == '.'))
        };
        let call = format!("{binding}.{method}(");
        self.masked
            .match_indices(&call)
            .filter(|(at, _)| bound_at(*at) && runs_unconditionally(&self.masked, *at))
            .map(|(at, _)| at)
            .filter(|at| self.line_at(*at) < read_line)
            .collect()
    }
}

/// One accepted owner call a keyed read is checked against.
struct KeyedCall<'a> {
    /// The test binding the owner is called on and the getter read from.
    binding: &'a str,
    method: &'a str,
    /// The verified keyed getter the assertion reads through.
    getter: &'a str,
    /// The literal the assertion expects the entry to hold.
    expected: &'a str,
    /// The owner's impl type, which `binding` must be built as.
    impl_type: &'a str,
    /// Whether the owner declares a return type.
    returns_value: bool,
    /// The insert key's argument position, receiver excluded.
    index: usize,
    /// The key the getter reads, as spelled in the assertion.
    key: &'a str,
    /// The map field the owner inserts into.
    path: &'a str,
    /// Whether `(type, ctor, field)` builds that field empty.
    starts_empty: &'a dyn Fn(&str, &str, &str) -> bool,
    /// How `(type, method, field, expected)` writes the field when it can
    /// never store `expected` itself; `None` otherwise.
    cannot_store: &'a dyn Fn(&str, &str, &str, &str) -> Option<EarlierWrite>,
}

/// RIPR-SPEC-0228 keyed reads: whether some owner call that
/// [`owner_call_precedes_read`] accepts passes `key` as its argument number
/// `index` (receiver excluded), so the entry the owner inserted under that
/// parameter is the one the test reads back. The call must be a bare
/// statement (`inv.ship("A", 3);`), optionally ending in `.unwrap()`,
/// `.expect(..)` or `?`, or bind its result only after one of those
/// (`let r = inv.ship("A", 3).unwrap();`): an owner that returned before the
/// insert would then have failed the test. A result kept or projected
/// unconsumed (`let r = inv.ship(..)`, `let _ = ..`, `.unwrap_err()`,
/// `.is_err()`, `.is_ok()`) or a call inside an assertion does not count,
/// and neither does a bound result named again before the read: a returned
/// `&mut Self` (`r.set("A", 7)`) writes the entry without naming the
/// binding. Fails closed on anything it cannot read.
fn owner_call_passes_key(
    body: &str,
    start_line: usize,
    read_line: usize,
    call: &KeyedCall,
) -> bool {
    let masked = mask_comments_and_strings(body);
    let normalize = |text: &str| text.trim().trim_start_matches('&').trim().to_string();
    let key = normalize(call.key);
    let name = format!("{}.{}", call.binding, call.method);
    let Some(lines_before) = read_line.checked_sub(start_line) else {
        return false;
    };
    let read_at: usize = masked
        .split_inclusive('\n')
        .take(lines_before)
        .map(str::len)
        .sum();
    // The read line must open with the assertion: `s.set("K", 5); assert_eq!(..)`
    // writes the entry on the read's own line, outside the checked window.
    if !masked
        .get(read_at..)
        .is_some_and(|line| line.trim_start().starts_with("assert"))
    {
        return false;
    }
    owner_calls_before_read(
        body,
        start_line,
        call.binding,
        call.method,
        read_line,
        Some(call.impl_type),
    )
    .into_iter()
    .any(|at| {
        let statement_start = masked[..at].rfind([';', '{', '}']).map_or(0, |i| i + 1);
        let Some((end, consumed)) = call_statement_tail(&masked, at, name.len() + 1) else {
            return false;
        };
        let prefix = masked[statement_start..at].trim();
        let shape = if prefix.is_empty() {
            consumed || !call.returns_value
        } else {
            consumed
                && plain_let_binding_name(prefix)
                    .is_some_and(|bound| bound_result_only_compared(&masked, end, read_at, bound))
        };
        // Cheap checks first: the constructor check may scan the index.
        shape
                && body
                    .get(at..)
                    .and_then(|text| super::activation::call_arguments(text, &name))
                    .and_then(|arguments| {
                        arguments
                            .get(call.index)
                            .map(|argument| normalize(argument))
                    })
                    .is_some_and(|argument| argument == key)
                && key_holds_between(&masked, end, read_at, &key)
                // An early `return` (a platform skip) anywhere before the read
                // passes without it.
                && !masked
                    .get(..read_at)
                    .is_none_or(|window| contains_as_whole_word(window, "return"))
                && only_getter_reads_between(&masked, end, read_at, call.binding, call.getter)
                && binding_starts_without_expected(body, &masked, statement_start, call)
    })
}

/// RIPR-SPEC-0228 rule 3 for keyed reads: between the owner call (ending
/// at `from`) and the read (at `to`) in masked `code`, `binding` may appear
/// only as `binding.getter(..)` through the verified read-only getter. Any
/// other mention (`s.set("K", 5)`, `s.m.clear()`, `&mut s`) may rewrite the
/// entry the read sees.
fn only_getter_reads_between(
    code: &str,
    from: usize,
    to: usize,
    binding: &str,
    getter: &str,
) -> bool {
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let Some(window) = code.get(from..to) else {
        return false;
    };
    let read = format!(".{getter}(");
    window.match_indices(binding).all(|(at, name)| {
        let after = &window[at + name.len()..];
        window[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| ident(ch) || ch == '.')
            || after.starts_with(ident)
            || after.starts_with(read.as_str())
    })
}

/// RIPR-SPEC-0228 keyed reads: whether the test builds `binding` with its
/// map field empty and, before the owner call (statement starting at
/// `call_start` in masked `code`), touches it only in ways that cannot
/// already store the expected value. The last `let [mut] binding` must be
/// `Type::ctor(..)`, or `Default::default()` annotated `: Type`, with
/// `Type` the owner's impl type and the constructor verified to build the
/// field empty ([`KeyedCall::starts_empty`]). Every later statement that
/// names `binding` must be a call `binding.m(..)` whose arguments are all
/// plain literals, none equal to the expected value, optionally ending in
/// `.unwrap()`, `.expect(..)` or `?`, to a method verified unable to store
/// the expected literal ([`KeyedCall::cannot_store`]); literal tokens are
/// read from the unmasked `body`. The binding must be declared once, at the
/// test's top level. A seeding call (`s.set("K", 5)`, `s.set("K", v)`), a
/// helper (`seed(&mut s)`), a struct literal and a seeding constructor
/// (`S::with("K", 5)`) all fail closed: the entry could already hold the
/// value the assertion expects whether or not the owner's insert ran.
fn binding_starts_without_expected(
    body: &str,
    code: &str,
    call_start: usize,
    call: &KeyedCall,
) -> bool {
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let Some(before) = code.get(..call_start) else {
        return false;
    };
    // The binding must be declared once, at the top level of the test: a
    // `let` in a nested block or a second `let` may not be the value the
    // owner call sees.
    let declarations: Vec<(usize, usize)> = before
        .match_indices("let ")
        .filter_map(|(at, keyword)| {
            if before[..at].chars().next_back().is_some_and(ident) {
                return None;
            }
            let rest = before[at + keyword.len()..].trim_start();
            let rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
            let after = rest.strip_prefix(call.binding)?;
            (!after.starts_with(ident)).then_some((at, before.len() - after.len()))
        })
        .collect();
    let [(let_at, after_name)] = declarations.as_slice() else {
        return false;
    };
    let after_name = *after_name;
    if !runs_unconditionally(code, *let_at) {
        return false;
    }
    let Some(declaration_end) = before[after_name..].find(';').map(|at| after_name + at) else {
        return false;
    };
    let Some((annotation, initializer)) = before[after_name..declaration_end].split_once('=')
    else {
        return false;
    };
    let (annotation, initializer) = (annotation.trim(), initializer.trim());
    let annotated = match annotation.strip_prefix(':').map(str::trim) {
        None => false,
        Some(ty)
            if ty == call.impl_type
                || ty
                    .strip_prefix(call.impl_type)
                    .is_some_and(|rest| rest.starts_with('<')) =>
        {
            true
        }
        _ => return false,
    };
    let constructor = if annotated && initializer == "Default::default()" {
        Some(super::builder_override::TRAIT_DEFAULT)
    } else {
        initializer
            .strip_prefix(call.impl_type)
            .and_then(|rest| rest.strip_prefix("::"))
            .and_then(|rest| {
                let name_len = rest.find(|ch: char| !ident(ch)).unwrap_or(rest.len());
                let (name, arguments) = rest.split_at(name_len);
                // The argument list must close the initializer.
                (!name.is_empty()
                    && arguments.starts_with('(')
                    && closing_paren(arguments).is_some_and(|close| close + 1 == arguments.len()))
                .then_some(name)
            })
    };
    if !constructor.is_some_and(|ctor| (call.starts_empty)(call.impl_type, ctor, call.path)) {
        return false;
    }
    let names_binding = |text: &str| {
        text.match_indices(call.binding).any(|(at, found)| {
            !text[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| ident(ch) || ch == '.')
                && !text[at + found.len()..].starts_with(ident)
        })
    };
    let expected = call.expected.trim();
    let expected = expected
        .strip_prefix("Some(")
        .and_then(|inner| inner.strip_suffix(')'))
        .unwrap_or(expected);
    let mut writers = 0usize;
    let mut accumulates = false;
    let mut start = declaration_end + 1;
    while start < call_start {
        let end = before[start..]
            .find(';')
            .map_or(call_start, |at| start + at);
        let statement = &before[start..end];
        let at = start + (statement.len() - statement.trim_start().len());
        start = end + 1;
        if !names_binding(statement) {
            continue;
        }
        let Some(method) = before[at..]
            .strip_prefix(call.binding)
            .and_then(|rest| rest.strip_prefix('.'))
            .map(|rest| &rest[..rest.find(|ch: char| !ident(ch)).unwrap_or(rest.len())])
            .filter(|method| !method.is_empty())
        else {
            return false;
        };
        let name = format!("{}.{method}", call.binding);
        let ends_here = before[at + name.len()..].starts_with('(')
            && call_statement_tail(code, at, name.len() + 1)
                .is_some_and(|(tail, _)| tail == end + 1);
        let literal_arguments = body
            .get(at..end)
            .and_then(|text| super::activation::call_arguments(text, &name))
            .is_some_and(|arguments| {
                arguments
                    .iter()
                    .all(|argument| literals_equal(argument, expected) == Some(false))
            });
        let Some(write) = (ends_here && literal_arguments)
            .then(|| (call.cannot_store)(call.impl_type, method, call.path, expected))
            .flatten()
        else {
            return false;
        };
        writers += usize::from(write != EarlierWrite::Reads);
        accumulates |= write == EarlierWrite::Accumulates;
    }
    // An accumulating call adds to whatever another call stored
    // (`add("K", 2); add("K", 3)` reaches 5).
    !(accumulates && writers > 1)
}

/// The offset of the `)` closing the `(` that opens `text`.
fn closing_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `key` names the same value from offset `from` (just past the
/// owner call) up to `to` (the read) in masked `code`: a literal always
/// does; a plain identifier does when nothing in between names it, so no
/// reassignment, shadow or mutation can change it. Anything else fails
/// closed.
fn key_holds_between(code: &str, from: usize, to: usize, key: &str) -> bool {
    if is_literal_key(key) {
        return true;
    }
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let Some(window) = code.get(from..to) else {
        return false;
    };
    !key.is_empty()
        && key.chars().all(ident)
        && !key.starts_with(|ch: char| ch.is_ascii_digit())
        && !window.match_indices(key).any(|(at, name)| {
            !window[..at].chars().next_back().is_some_and(ident)
                && !window[at + name.len()..].starts_with(ident)
        })
}

/// Whether nothing from the first unconditional `binding.method(..)` call
/// before `read_line` up to that line may write through `binding` or copy
/// what the call left, so the read sees the owner's value and nothing else
/// holds it. Fails closed:
/// - every owner call in the window must be a bare statement
///   `binding.method(..);`, optionally ending in `.unwrap()`, `.expect(..)`
///   or `?`: a bound or chained result (`let o = order.add(..)`,
///   `order.add(..).clear()`) may write through `binding` without naming it;
/// - the read line must start with its assertion, so nothing earlier on it
///   runs between;
/// - any other statement in the window may name `binding` only as a plain
///   field read that is a whole `assert!`/`assert_eq!`/`assert_ne!`
///   argument (`assert_eq!(order.total, 4)`); any other mention
///   (`order.log.clear()`, `let before = order.log.clone()`,
///   `order.log[0] = ..`, `&mut order`, a `ref mut` pattern, a block)
///   refuses. Starting at the first call, not the last, also refuses a
///   snapshot taken between two calls, however it is spelled.
pub(in crate::analysis) fn binding_untouched_after_owner_call(
    body: &str,
    start_line: usize,
    binding: &str,
    method: &str,
    read_line: usize,
) -> bool {
    let masked = mask_comments_and_strings(body);
    let Some(lines_before) = read_line.checked_sub(start_line) else {
        return false;
    };
    let read_at: usize = masked
        .split_inclusive('\n')
        .take(lines_before)
        .map(str::len)
        .sum();
    if !masked
        .get(read_at..)
        .is_some_and(|line| line.trim_start().starts_with("assert"))
    {
        return false;
    }
    binding_untouched_after_owner_call_at_offset(&masked, binding, method, read_at)
}

/// The exact current assertion, including same-line setup, rather than the
/// physical line's first statement. Duplicate identical same-line assertions
/// have no unique coordinate and refuse. All preceding statements still enter
/// the existing receiver-currentness walk.
pub(in crate::analysis) fn binding_untouched_before_assertion(
    body: &str,
    start_line: usize,
    binding: &str,
    method: &str,
    read_line: usize,
    assertion_text: &str,
) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let Some(parsed) = crate::analysis::syntax::parse_clean_source_file(body) else {
        return false;
    };
    let masked = mask_comments_and_strings(body);
    let assertion_text = assertion_text.trim().trim_end_matches(';').trim_end();
    let matches: Vec<_> = parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| call.syntax().text().to_string().trim() == assertion_text)
        .filter_map(|call| {
            let at = usize::from(call.syntax().text_range().start());
            (start_line + body[..at].matches('\n').count() == read_line).then_some(at)
        })
        .collect();
    let [read_at] = matches.as_slice() else {
        return false;
    };
    // The oracle must itself be an eagerly executed top-level statement.
    let statement_start = masked[..*read_at]
        .rfind([';', '{', '}'])
        .map_or(0, |at| at + 1);
    if !masked[statement_start..*read_at].trim().is_empty()
        || !runs_unconditionally(&masked, *read_at)
    {
        return false;
    }
    binding_untouched_after_owner_call_at_offset(&masked, binding, method, *read_at)
}

fn binding_untouched_after_owner_call_at_offset(
    masked: &str,
    binding: &str,
    method: &str,
    read_at: usize,
) -> bool {
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let call = format!("{binding}.{method}(");
    let Some(call_at) = masked[..read_at]
        .match_indices(&call)
        .map(|(at, _)| at)
        .find(|at| {
            !masked[..*at]
                .chars()
                .next_back()
                .is_some_and(|before| ident(before) || before == '.')
                && runs_unconditionally(masked, *at)
        })
    else {
        return false;
    };
    let statement_start = masked[..call_at]
        .rfind([';', '{', '}'])
        .map_or(0, |index| index + 1);
    if !masked[statement_start..call_at].trim().is_empty() {
        return false;
    }
    let Some(mut window_at) = bare_call_end(&masked[..read_at], call_at, call.len()) else {
        return false;
    };
    while window_at < read_at {
        let statement_len = masked[window_at..read_at]
            .find(';')
            .map_or(read_at - window_at, |semi| semi + 1);
        let statement = &masked[window_at..window_at + statement_len];
        let leading = statement.len() - statement.trim_start().len();
        // A later owner call on the binding, itself a bare statement whose
        // arguments do not name the binding: an argument runs before the
        // call and may copy what the earlier one left
        // (`order.add((snap = order.log.clone(), 4).1)`).
        if statement.trim_start().starts_with(&call)
            && bare_call_end(&masked[..read_at], window_at + leading, call.len())
                == Some(window_at + statement_len)
            && statement.trim_start()[call.len()..]
                .match_indices(binding)
                .all(|(at, name)| {
                    let arguments = &statement.trim_start()[call.len()..];
                    arguments[..at].chars().next_back().is_some_and(ident)
                        || arguments[at + name.len()..].starts_with(ident)
                })
        {
            window_at += statement_len;
            continue;
        }
        if !plain_assertion_or_unrelated(statement.trim_end_matches(';'), binding) {
            return false;
        }
        window_at += statement_len;
    }
    true
}

/// The offset just past the `;` that ends the bare call statement whose
/// `binding.method(` (`call_len` bytes) starts at `call_at` in masked
/// `code`. Only `.unwrap()`, `.expect(..)` or `?` may follow the call: they
/// consume its result, so a returned `&mut Self` is never written.
fn bare_call_end(code: &str, call_at: usize, call_len: usize) -> Option<usize> {
    call_statement_tail(code, call_at, call_len).map(|(end, _)| end)
}

/// [`bare_call_end`]'s end offset, with whether `.unwrap()`, `.expect(..)`
/// or `?` consumed the call's result before the `;`.
pub(in crate::analysis) fn call_statement_tail(
    code: &str,
    call_at: usize,
    call_len: usize,
) -> Option<(usize, bool)> {
    let args_at = call_at + call_len;
    let mut depth = 0usize;
    let mut close = None;
    for (offset, ch) in code.get(args_at..)?.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => {
                close = Some(args_at + offset);
                break;
            }
            ')' => depth -= 1,
            _ => {}
        }
    }
    let after_call = code.get(close? + 1..)?.trim_start();
    let mut tail = after_call;
    loop {
        if let Some(rest) = tail.strip_prefix(".unwrap()") {
            tail = rest.trim_start();
        } else if let Some(rest) = tail.strip_prefix('?') {
            tail = rest.trim_start();
        } else if let Some(rest) = tail.strip_prefix(".expect(") {
            let end = rest.find(')')?;
            if rest[..end].contains('(') {
                return None;
            }
            tail = rest[end + 1..].trim_start();
        } else {
            break;
        }
    }
    tail.starts_with(';')
        .then(|| (code.len() - tail.len() + 1, tail.len() < after_call.len()))
}

/// Whether every mention of `bound` in masked `code` between `from` and
/// `to` is a whole operand of an assertion macro, first
/// (`assert_eq!(receipt, ..)`) or last (`assert_eq!(.., receipt);`): a
/// comparison only borrows the value, while any other use
/// (`receipt.set(..)`, `let _ = receipt;`, `assert!(touch(receipt))`) may
/// write through a returned `&mut Self`.
fn bound_result_only_compared(code: &str, from: usize, to: usize, bound: &str) -> bool {
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let Some(window) = code.get(from..to) else {
        return false;
    };
    window.match_indices(bound).all(|(at, name)| {
        let before = &window[..at];
        let after = &window[at + name.len()..];
        if before.chars().next_back().is_some_and(ident) || after.starts_with(ident) {
            return true;
        }
        // Split on `;` only: a struct literal operand holds braces.
        let statement = before.rfind(';').map_or(before, |i| &before[i + 1..]);
        let before = before.trim_end();
        let after = after.trim_start();
        // Only the std assertion opener, and no other macro before the
        // mention: `assert_reset!(r, 7)` or `assert_eq!(x, touch!(r))` may
        // write through `r`.
        let head = statement.trim_start();
        let Some(inner) = ["assert_eq!(", "assert_ne!(", "assert!("]
            .iter()
            .find_map(|opener| head.strip_prefix(opener))
        else {
            return false;
        };
        !inner.contains('!')
            && ((inner.trim().is_empty() && after.starts_with(','))
                || (before.ends_with(',')
                    && after
                        .strip_prefix(')')
                        .is_some_and(|rest| rest.trim_start().starts_with(';'))))
    })
}

/// The `NAME` of `let NAME =` or `let mut NAME =` with one plain
/// identifier: the bound value is the consumed result, not a guard or a
/// projection of it.
fn plain_let_binding_name(prefix: &str) -> Option<&str> {
    let rest = prefix.strip_prefix("let ")?.strip_suffix('=')?.trim();
    let name = rest.strip_prefix("mut ").map_or(rest, str::trim);
    (name != "_"
        && name
            .chars()
            .next()
            .is_some_and(|first| first.is_alphabetic() || first == '_')
        && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_'))
    .then_some(name)
}

/// Whether a masked `statement` (no trailing `;`) leaves `binding` alone:
/// it does not name it, or names it only as plain field reads that are
/// whole arguments of a top-level `assert!`/`assert_eq!`/`assert_ne!` with
/// no block, closure or nested macro other than `vec!`/`format!`.
fn plain_assertion_or_unrelated(statement: &str, binding: &str) -> bool {
    // #14089: Unicode `XID_Continue`, so a mark such as the virama U+094D
    // does not split `क्order` into `order`.
    let ident = |ch: char| ch == '_' || unicode_ident::is_xid_continue(ch);
    let mentions: Vec<usize> = statement
        .match_indices(binding)
        .map(|(at, _)| at)
        .filter(|at| {
            !statement[..*at].chars().next_back().is_some_and(ident)
                && !statement[at + binding.len()..].starts_with(ident)
        })
        .collect();
    if mentions.is_empty() {
        return true;
    }
    let trimmed = statement.trim_start();
    let opener = ["assert!(", "assert_eq!(", "assert_ne!("]
        .iter()
        .find(|plain| trimmed.starts_with(**plain));
    // `reset![order]` and other macros may write through the binding.
    opener.is_some_and(|opener| {
        let inner = &trimmed[opener.len()..];
        inner.match_indices('!').all(|(bang, _)| {
            let invoked = inner[bang + 1..].starts_with(['(', '[', '{']);
            let name_start = inner[..bang]
                .char_indices()
                .rev()
                .find(|&(_, ch)| !ident(ch))
                .map_or(0, |(index, ch)| index + ch.len_utf8());
            !invoked
                || (matches!(&inner[name_start..bang], "vec" | "format")
                    && !inner[..name_start].ends_with(':'))
        })
    }) && !statement.contains(['{', '|'])
        && mentions.iter().all(|at| {
            let before = statement[..*at].trim_end();
            let mut rest = &statement[at + binding.len()..];
            while let Some(member) = rest.strip_prefix('.') {
                let len = member.find(|ch: char| !ident(ch)).unwrap_or(member.len());
                if len == 0 {
                    return false;
                }
                rest = &member[len..];
            }
            // A whole argument of the assertion itself, not of a call
            // nested in it (`assert!(reset(&mut (order)))`).
            before.matches('(').count() == before.matches(')').count() + 1
                && (before.ends_with('(') || before.ends_with(','))
                && rest.trim_start().starts_with([',', ')'])
        })
}

/// Whether the test body calls `method` on anything but `binding`: another
/// receiver (`expected.add(..)`, `o.add(..)` in a block), a path call
/// (`Order::add(&mut expected, ..)`) or a chained receiver
/// (`Order::new().add(..)`). Such a value may carry the owner's changed
/// value into the other side of the equality, which then cannot fail on it.
/// Fails closed: a call on an unrelated value also counts.
pub(in crate::analysis) fn owner_called_on_other_receiver(
    body: &str,
    binding: &str,
    method: &str,
) -> bool {
    let masked = mask_comments_and_strings(body);
    // #14089: Unicode `XID_Continue`, so a mark such as the virama U+094D
    // does not split `क्order` into `order`.
    let ident = |ch: char| ch == '_' || unicode_ident::is_xid_continue(ch);
    masked.match_indices(method).any(|(at, name)| {
        let before = &masked[..at];
        if before.chars().next_back().is_some_and(ident)
            || masked[at + name.len()..].starts_with(ident)
        {
            // Part of a longer name.
            return false;
        }
        // A path (`Order::add(..)`, `let f = Order::add;`) may run the owner
        // on any value.
        if before.trim_end().ends_with("::") {
            return true;
        }
        let Some(receiver_end) = before.trim_end().strip_suffix('.').map(str::len) else {
            // A free function or local of the same name is not the method.
            return false;
        };
        let receiver_end = masked[..receiver_end].trim_end().len();
        let receiver_start = masked[..receiver_end]
            .char_indices()
            .rev()
            .find(|&(_, ch)| !ident(ch))
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        masked[..receiver_start].trim_end().ends_with('.')
            || masked[receiver_start..receiver_end] != *binding
    })
}

/// RIPR-SPEC-0228 keyed reads: the field path `<path>` when file line
/// `line` of the owner whose source text `owner_body` starts at file line
/// `owner_start_line` begins with a `self.<path>.insert(` statement at the
/// top level of the owner body, outside any branch, loop, block or closure;
/// `None` otherwise. An insert under
/// `if qty > 100 { .. }` runs only for some inputs, so a test reading the
/// key back says nothing about it unless its inputs reach the branch.
pub(in crate::analysis) fn unconditional_owner_insert_field(
    owner_body: &str,
    owner_start_line: usize,
    line: usize,
) -> Option<String> {
    let masked = mask_comments_and_strings(owner_body);
    let lines_before = line.checked_sub(owner_start_line)?;
    let line_at: usize = masked
        .split_inclusive('\n')
        .take(lines_before)
        .map(str::len)
        .sum();
    let text = masked.get(line_at..)?;
    let at = line_at + (text.len() - text.trim_start().len());
    // The statement must be the insert itself (`self.a.b.insert(`), not a
    // call that hands it to a closure (`self.items.iter().for_each(|k| ..)`).
    text.trim_start()
        .split_once('(')
        .and_then(|(target, _)| target.strip_prefix("self."))
        .and_then(|target| target.strip_suffix(".insert"))
        .filter(|path| {
            path.split('.').all(|segment| {
                !segment.is_empty() && segment.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
            })
        })
        .filter(|_| runs_unconditionally(&masked, at))
        .map(str::to_string)
}

/// Whether the call at `at` in a test body (masked, starting at its `fn`)
/// is a top-level statement of that body: not inside a nested block, branch,
/// loop or closure, any of which may never run it. Fails closed.
pub(in crate::analysis) fn runs_unconditionally(masked: &str, at: usize) -> bool {
    let before = &masked[..at];
    let depth = before.matches('{').count() as isize - before.matches('}').count() as isize;
    let statement_start = before.rfind([';', '{', '}']).map_or(0, |index| index + 1);
    depth == 1 && !before[statement_start..].contains('|')
}

/// For a `MatchArm` probe expression, extract only the "variant" tokens —
/// the identifier segments that appear immediately after a `::` separator.
/// These are the arm-specific tokens that can confirm an assertion targets
/// this arm rather than a sibling sharing the same enum qualifier.
///
/// Example: `"Mode::Frozen => -1,"` → `["Frozen"]`.
/// Example: `"Status::Active | Status::Idle => 0,"` → `["Active", "Idle"]`.
/// Example: `"None => 0,"` → `[]` (no `::` in expression).
fn match_arm_variant_tokens(expression: &str) -> Vec<String> {
    let mut variants = Vec::new();
    let bytes = expression.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i + 1 < len {
        if bytes[i] == b':' && bytes[i + 1] == b':' {
            // skip "::"
            i += 2;
            // collect the identifier that follows
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if i > start {
                let variant = &expression[start..i];
                if extract_identifier_tokens(variant).contains(&variant.to_string()) {
                    variants.push(variant.to_string());
                }
            }
        } else {
            i += 1;
        }
    }
    variants
}

#[allow(
    clippy::too_many_arguments,
    reason = "reveal's grouped inputs plus the optional RIPR-SPEC-0229 arm selector"
)]
fn analyze_related_assertions(
    probe: &Probe,
    analysis_expression: &str,
    related_tests: &[(&TestSummary, RelationReason)],
    owner_local_bindings: &[String],
    same_name_import_defeats: &dyn Fn(&TestSummary, &str) -> bool,
    cross_package_name_defeats: &dyn Fn(&TestSummary, &str) -> bool,
    return_admission: &ReturnOracleAdmission<'_>,
    arm_selector: Option<&ArmSelector>,
) -> RevealAssertionAnalysis {
    let probe_tokens = if let Some(fields) = changed_literal_fields(probe) {
        // The diff changed some initializers of a struct literal and left the
        // rest: only the changed fields' text names the behavior, so an
        // assertion on an untouched field (`url` beside a changed
        // `timeout_ms`) observes nothing the diff moved.
        fields
            .iter()
            .flat_map(|(name, text)| extract_identifier_tokens(&format!("{name} {text}")))
            .collect()
    } else if is_effect_family(&probe.family) {
        // An effect target rooted at a binding the owner itself introduces
        // (`let table = ..; table.validate()?;`) names a value no test can
        // hold: a test's same-named local is a different binding, so the
        // shared name is coincidence, not observation of the effect. The
        // field and method tokens of the target still confirm.
        effect_target_tokens(analysis_expression)
            .into_iter()
            .filter(|token| !owner_local_bindings.contains(token))
            .collect()
    } else {
        // #10479: a literal-only integer expression (`8 * 100`) returns its
        // folded value (`800`), which an exact-value assertion pins. Digit
        // tokens stay owner-scoped below, so the fold confirms only an
        // assertion bound to the owner's result. A value of one or two digits
        // is no token, as for a bare literal: `1` or `2` would match any
        // assertion that mentions them (`one() + 1 == 2`).
        let mut tokens = extract_identifier_tokens(analysis_expression);
        // The folded value goes through the same token reader, so the one
        // token-length rule in `extract_identifier_tokens` decides.
        tokens.extend(
            super::value_transfer::fold_literal_integer(analysis_expression)
                .into_iter()
                .flat_map(|folded| extract_identifier_tokens(&folded)),
        );
        tokens
    };
    let effect_literals = if is_effect_family(&probe.family) {
        rust_string_literals(analysis_expression)
    } else {
        Vec::new()
    };
    // For MatchArm: collect variant-only tokens (post-`::`) for the specificity
    // check. Qualifier tokens (e.g. the type name before `::`) are excluded so
    // that a sibling-arm assertion sharing the qualifier cannot spuriously
    // confirm observation of this arm.
    let match_arm_variants = if matches!(probe.family, ProbeFamily::MatchArm) {
        match_arm_variant_tokens(analysis_expression)
    } else {
        Vec::new()
    };
    // For MatchArm: string literals in the arm PATTERN (left of `=>`) are the
    // parser-owned identity of a literal arm (`"sensor"` in
    // `"sensor" => "sensor-v2",`). Result-side literals never confirm: a
    // sibling arm returning the same literal does not select this arm.
    // A sibling arm's pattern literals never overlap this arm's pattern, so
    // literal confirmation keeps the sibling rejection that variant-only
    // matching provides. No `=>` means no statically established pattern.
    let match_arm_literals = if matches!(probe.family, ProbeFamily::MatchArm) {
        match_arm_pattern_literals(analysis_expression)
    } else {
        Vec::new()
    };
    // A literal/variant match does not establish that an arm guard evaluated
    // true. Preserve the arm as an explicit unverified observation until a
    // producer-owned guard witness exists.
    let match_arm_guarded = matches!(probe.family, ProbeFamily::MatchArm)
        && match_arm_pattern_has_guard(analysis_expression);
    // For probes whose changed expression constructs an exact error variant
    // (`Err(Type::Variant)`): collect the variant-only token (the identifier
    // after the last `::`) so that a sibling-variant assertion that pins a
    // different variant of the same error type cannot confirm this probe.
    // RIPR-SPEC-0106 (Part B). The guard keys on the changed expression, not
    // the family label: a `return_value` probe on an `Err(...)` construction
    // would otherwise credit a sibling-variant oracle through the shared enum
    // qualifier token — and a `field_construction` probe whose field is an
    // `Err(...)` construction (`outcome: Err(CalcError::TooLarge)`) has the
    // same shared-qualifier exposure.
    let error_construction_path = if matches!(
        probe.family,
        ProbeFamily::ErrorPath | ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    ) {
        error_path_variant_path(&probe.expression)
            .or_else(|| error_path_variant_path(analysis_expression))
    } else {
        None
    };
    let error_construction_variant = error_construction_path
        .as_deref()
        .and_then(|path| path.rsplit("::").next())
        .map(str::to_string);
    // #7063: a payload-carrying construction whose variant the change kept
    // (or whose old text is unknown) may have changed only its payload.
    // A changed variant is seen by a variant pin, as before.
    let owner_pin_required = return_admission.returned_closure_pin_required
        || matches!(
            probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        ) && error_construction_path.as_deref().is_some_and(|path| {
            (super::text::variant_carries_payload(&probe.expression, path)
                || super::text::variant_carries_payload(analysis_expression, path))
                && probe
                    .before
                    .as_deref()
                    .and_then(error_path_variant_path)
                    .is_none_or(|before| variant_key(&before) == variant_key(path))
        });
    // The enum segment before the variant (`PayError` in
    // `PayError::Insufficient`): the shared qualifier a sibling-variant pin
    // names. See `names_only_sibling_variants`.
    let error_construction_qualifier = error_construction_path
        .as_deref()
        .and_then(|path| path.rsplit("::").nth(1))
        .filter(|qualifier| !qualifier.is_empty())
        .map(str::to_string);
    // #3700 (final consolidation): a wrapper error seam
    // (`callee(..).map_err(..)`) whose changed expression carries no
    // parseable variant has no statically establishable variant identity —
    // whether the wrapper faithfully carries the callee's error variant
    // through the boxed conversion is not statically resolvable. Such a seam
    // therefore NEVER confirms observation from lexical matching (every
    // confirming signal is token coincidence by construction); it stays
    // below `exposed` and carries the typed
    // `wrapper_error_binding_unresolved` limitation attached by
    // `apply_wrapper_error_binding_limit` (analysis/language/rust/oracles.rs).
    let wrapper_seam = error_construction_variant.is_none()
        && matches!(
            probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        )
        && wrapper_error_seam_expression(&[probe.expression.as_str(), analysis_expression]);
    // #5830: on a value probe, a token naming the owner's own parameter or
    // `let` local (`subtotal` in `subtotal * 8 / 100`, `sku` in
    // `sku.get_unchecked(start..)`) is a binding no test holds, and a
    // numeric literal (`100`) matches any test input of the same number.
    // Both confirm only in an assertion that calls the owner. Effect
    // families already drop owner locals from their tokens above and keep
    // parameters, because a test commonly passes its receiver by the same
    // name.
    // The constructed field's own name stays a confirming token even when
    // it is also a parameter (`storage` in the shorthand `HirLet { storage }`):
    // `statement.storage` names the field, not the binding. A return-value
    // probe on a field initializer of the returned literal (`storage,`) has
    // the same shape.
    // The probe's own changed text names the field; the analysis expression
    // may be the whole enclosing literal.
    let field_fragment = matches!(probe.family, ProbeFamily::FieldConstruction)
        || probe.expression.trim_end().ends_with(',');
    let constructed_field = field_fragment
        .then(|| constructed_field_name(&probe.expression))
        .flatten();
    let owner_scoped_tokens: Vec<String> = if matches!(
        probe.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    ) {
        probe_tokens
            .iter()
            .filter(|token| constructed_field != Some(token.as_str()))
            .filter(|token| {
                return_admission.owner_parameters.contains(token)
                    || owner_local_bindings.contains(token)
                    || token.starts_with(|ch: char| ch.is_ascii_digit())
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    // #13037: a returned tail that is one owner parameter or local (`amount`)
    // is spelled only by that name, so a test that names it names its own
    // binding (`let amount = discounted(100, true)`), whichever branch the
    // call took. Such a name confirms nothing even in an owner-bound
    // assertion; the branch-reading pins (#14950) still can. A numeric
    // literal tail (`105`) keeps its token credit: it names the value, not a
    // binding.
    let bare_owner_name_tail = matches!(probe.family, ProbeFamily::ReturnValue)
        && owner_scoped_tokens.iter().any(|token| {
            token == probe.expression.trim() && !token.starts_with(|ch: char| ch.is_ascii_digit())
        });
    // #12110: the error variant an `error_path` change replaced, when the
    // paired old text names a different one.
    let removed_variant = matches!(probe.family, ProbeFamily::ErrorPath)
        .then(|| {
            let removed = probe.before.as_deref().and_then(error_path_variant_path)?;
            let removed = removed.rsplit("::").next()?;
            (error_construction_variant.as_deref() != Some(removed)).then(|| removed.to_string())
        })
        .flatten();
    // A plain return's shared tokens survive the edit and cannot confirm it.
    // Association keeps the full token set; producer-bound return/field/effect
    // witnesses retain their existing authority. No-before probes keep the
    // prior lexical behavior.
    let delta_tokens = probe
        .before
        .as_deref()
        .filter(|before| {
            !before.trim().is_empty()
                && matches!(probe.family, ProbeFamily::ReturnValue)
                && changed_literal_fields(probe).is_none()
        })
        .map(|before| {
            let mut before_tokens = extract_identifier_tokens(before);
            before_tokens.extend(
                super::value_transfer::fold_literal_integer(before)
                    .into_iter()
                    .flat_map(|folded| extract_identifier_tokens(&folded)),
            );
            let mut delta: Vec<String> = probe_tokens
                .iter()
                .filter(|token| !before_tokens.contains(token))
                .cloned()
                .collect();
            // #13533: an owner parameter the change depends on may confirm
            // observation when the edit introduced a token of its own AND
            // that token is derived from the parameter — the changed
            // expression calls a method on it (`hay.is_empty()`), so the
            // parameter is the receiver of the new behavior. A changed tail
            // that introduced no token still confirms nothing
            // (`bare_owner_name_tail`), and a token introduced away from the
            // parameter (`String::from`) does not make the parameter an
            // observer.
            if !delta.is_empty() {
                let owner_parameters: Vec<String> = probe_tokens
                    .iter()
                    .filter(|token| {
                        owner_scoped_tokens.contains(token)
                            && *token != probe.expression.trim()
                            && delta.iter().any(|introduced| {
                                probe.expression.contains(&format!("{token}.{introduced}"))
                            })
                    })
                    .cloned()
                    .collect();
                for token in owner_parameters {
                    if !delta.contains(&token) {
                        delta.push(token);
                    }
                }
            }
            delta
        });
    let match_context = RevealMatchContext {
        confirmation_tokens: delta_tokens.as_deref(),
        probe_tokens: &probe_tokens,
        effect_literals: &effect_literals,
        match_arm_variants: &match_arm_variants,
        match_arm_literals: &match_arm_literals,
        match_arm_guarded,
        error_construction_variant: error_construction_variant.as_deref(),
        error_construction_qualifier: error_construction_qualifier.as_deref(),
        family: &probe.family,
        wrapper_seam,
        // #3709: the owner's bare name is the segment after the symbol's
        // final `::` separator (`src/lib.rs::impl Discount::score` -> `score`,
        // `src/lib.rs::expect_response` -> `expect_response`).
        owner_callee: probe.owner.as_ref().and_then(|symbol| {
            let name = symbol.0.rsplit("::").next()?;
            (!name.is_empty()).then_some(name)
        }),
        arm_selector: arm_selector.filter(|_| matches!(probe.family, ProbeFamily::MatchArm)),
        arm_result_remapped: arm_selector.is_some_and(ArmSelector::result_remapped)
            && matches!(probe.family, ProbeFamily::MatchArm),
        arm_inputs_readable: false,
        arm_pattern_pinned: false,
        arm_lent_selected: false,
        owner_scoped_tokens: &owner_scoped_tokens,
        owner_shadowed: false,
        sibling_excluded: false,
        owner_pin_required,
        removed_variant_arm: removed_variant
            .as_deref()
            .zip(arm_selector.filter(|_| matches!(probe.family, ProbeFamily::ErrorPath))),
        removed_variant_selected: false,
    };
    let confirm_required = needs_token_confirmation(&probe.family);
    let predicate_family = matches!(probe.family, ProbeFamily::Predicate);
    let predicate_field = predicate_family
        .then(|| {
            return_admission
                .record_field_line
                .and_then(|record| predicate_initialized_field(record.line, &probe.expression))
        })
        .flatten();
    // #14701: the field of the owner's returned record this probe sets.
    let record_field = match probe.family {
        ProbeFamily::FieldConstruction => return_admission.record_field_line.and(constructed_field),
        ProbeFamily::Predicate => predicate_field,
        _ => None,
    };
    // RIPR-SPEC-0040 builder override (#6613): the fields a changed struct
    // literal (`return_value`) or field initializer (`field_construction`)
    // writes. Such a field's token confirms nothing in an assertion that
    // reads the field only after the test overwrote it on the owner's result.
    let override_fields: Vec<String> = match probe.family {
        ProbeFamily::ReturnValue => {
            let fields = changed_literal_fields(probe)
                .map(|fields| fields.into_iter().map(|(name, _)| name).collect())
                .unwrap_or_else(|| struct_literal_fields(&probe.expression));
            if !fields.is_empty() {
                fields
            } else if constructed_field.is_some() {
                constructed_field.map(str::to_string).into_iter().collect()
            } else {
                struct_literal_fields(analysis_expression)
            }
        }
        ProbeFamily::FieldConstruction => {
            constructed_field.map(str::to_string).into_iter().collect()
        }
        _ => changed_literal_fields(probe)
            .map(|fields| fields.into_iter().map(|(name, _)| name).collect())
            .unwrap_or_default(),
    };
    // #15274: a changed field of the owner's returned record whose name is
    // too short to be a token (`y: 0` to `y: 1`) gives an assertion no
    // name to share, so `assert_eq!(shift(3).y, 1)` could never confirm the
    // change. Such a field confirms only through a `.y` read on the owner's
    // own result (`reads_owner_result_field`), never by the bare name.
    let short_record_fields: Vec<String> = match probe.family {
        ProbeFamily::FieldConstruction => record_field.map(str::to_string).into_iter().collect(),
        ProbeFamily::ReturnValue => changed_literal_fields(probe)
            .map(|fields| fields.into_iter().map(|(name, _)| name).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
    .into_iter()
    .filter(|name| extract_identifier_tokens(name).is_empty())
    .collect();
    // #16551: a changed field of a returned literal long enough to be a
    // token. `q.lift` on a value the test built, or on a loop variable that
    // shadows the owner's binding with one, shares the name and nothing
    // else.
    let named_literal_fields: Vec<String> = match probe.family {
        ProbeFamily::ReturnValue => changed_literal_fields(probe)
            .map(|fields| fields.into_iter().map(|(name, _)| name).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
    .into_iter()
    .filter(|name| !extract_identifier_tokens(name).is_empty())
    .collect();
    let override_owner = probe
        .owner
        .as_ref()
        .and_then(|symbol| OwnerCall::from_symbol(&symbol.0));
    let mut override_setters = Vec::new();
    if let Some(impl_type) = override_owner.and_then(|owner| owner.impl_type()) {
        for field in &override_fields {
            for setter in setter_names(field) {
                if (return_admission.setter_writes_field)(impl_type, &setter, field) {
                    override_setters.push(setter);
                }
            }
        }
    }
    let override_owner = override_owner.map(|owner| owner.with_setters(&override_setters));
    // RIPR-SPEC-0228: a field-path collection write (`self.log.push(..)`) is
    // observed by a read of that field, never by a shared name alone.
    let field_write = field_collection_write_path(&probe.expression);
    let insert_key_index = field_collection_insert_key(&probe.expression).and_then(|key| {
        return_admission
            .owner_argument_names
            .iter()
            .position(|name| *name == key)
    });
    let mut override_defeated = false;
    let mut related = Vec::new();
    let mut strongest = OracleStrength::None;
    let mut strongest_kind = OracleKind::Unknown;
    let mut strongest_proximity_only = false;
    let mut strongest_observation_confirmed = false;
    let mut strongest_identity = false;
    let mut strongest_reason = None;
    let mut matched_any = false;
    let mut owner_pin_credited = false;
    let mut removed_variant_pin_credited = false;
    let mut fixture_receiver_credited = false;
    let mut refused_context = false;
    // For families that need token confirmation: start pessimistic and clear
    // once a token_match fires.
    let mut observation_unverified = false;
    // Set when a matched assertion came from a test that cannot confirm a
    // match arm (#6297), so the unconfirmed summary can say why rather than
    // claim no assertion names the arm.
    let mut proximity_confirmation_withheld = false;
    // #14206: the selected oracle calls the owner but cannot observe the
    // call's value, so the summary can say that.
    let mut strongest_owner_value_masked = false;
    // When any related test is tied to the owner by a call, helper chain,
    // assertion affinity or seam callee, reach comes from that test.
    // Same-file and same-module relations do not count: `reach.rs` treats
    // them as proximity with no reach. A test related only because its name or
    // path contains a changed token or the owner's name, with no captured
    // call, helper chain or assertion affinity (`WeakTokenSubstring`,
    // `OwnerNamedTest`), may never run the changed code, so its
    // assertions stay visible but cannot supply the credited oracle: a test
    // named `malformedsource_variant_is_distinct` that pins
    // `ParseError::MalformedSource == ParseError::MalformedSource` observes
    // nothing the changed `try_parse` does (#4486). Same-file and same-module
    // tests keep crediting: they commonly exercise a private helper through
    // the module's own entry point, which the relation cannot see.
    let name_only = is_name_only_relation;
    let credits = oracle_crediting_relations(related_tests);
    // A seam callee call runs the seam's callee, not the owner (`reach.rs`
    // keeps it out of owner reach), so it cannot be the reaching test that
    // withholds a same-file match-arm confirmation below.
    let owner_reaching_related = related_tests.iter().any(|(_, reason)| {
        *reason != RelationReason::SeamCalleeCall
            && !name_only(*reason)
            && !is_proximity_only(*reason)
    });

    // The owner-reaching test's own assertion may sit inside a macro the
    // index cannot read (`assert_rate!(owner(4), 12)`), so a sibling's
    // oracle is not provably unrelated; the established allowance holds.
    let reaching_test_has_opaque_macro = related_tests.iter().any(|(test, reason)| {
        *reason != RelationReason::SeamCalleeCall
            && !name_only(*reason)
            && !is_proximity_only(*reason)
            && invokes_opaque_macro(&test.body)
    });

    let names_shared_variant = matches!(probe.family, ProbeFamily::MatchArm)
        || (matches!(
            probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        ) && (changed_error_variant(&probe.expression).is_some()
            // A change confined to the payload line of a multiline
            // `Err::<T, E>(\n E::X,\n)` leaves only `E::X,` in the probe
            // expression; the enclosing constructor is in the analysis
            // expression (#7094 review).
            || error_construction_path.is_some()));

    // #7763, #9167: a same-file/module test that calls nothing reaching the
    // owner cannot supply an oracle while another related test reaches the
    // owner. Its assertion (a shared reason string, or any value) belongs to
    // some other function; crediting it flipped `reachable_unrevealed` to
    // `weakly_exposed` on an edit to a test that never runs the owner.
    // Possible opaque macros or transitive owner calls keep the established
    // allowance, and the uncredited row stays listed as `no_call_path`.
    // Shared-variant probes (match arms, exact error variants) keep their
    // dedicated confirmation-withheld path above (#6297, #7063).
    for (test, reason) in related_tests {
        let relation_reason = Some(*reason);
        let relation_confidence = Some(reason.confidence());
        let unrelated_proximity = owner_reaching_related
            && !names_shared_variant
            && is_proximity_only(*reason)
            && !reaching_test_has_opaque_macro
            && !invokes_opaque_macro(&test.body)
            && !(return_admission.proximity_may_reach_owner)(test);
        let credits_oracle = credits(*reason) && !unrelated_proximity;
        // #6297: a match arm's variant (`Unit::Fortnight`) names an enum value
        // that every function handling the enum shares, so unlike a
        // return-value token it does not tie an assertion to the owner (the
        // arm's string literals are already scoped to owner calls for the same
        // reason). When another related test reaches the owner by a call, a
        // test related only by proximity (same file or module) still credits
        // strength but cannot confirm the arm. A same-file
        // `matches!(Unit::from_str(..), Ok(Unit::Fortnight))` confirmed the
        // `seconds` arm, so the arm's verdict followed edits to a test that
        // never runs `seconds`.
        //
        // An exact error variant (`Err(PayError::Limit)`) is the same kind of
        // shared enum value: a same-file `matches!(refund(..),
        // Err(PayError::Limit))` must not confirm `deposit_cap`'s
        // `return Err(PayError::Limit)` while another test reaches
        // `deposit_cap` (#7063).
        let confirms_observation = !(names_shared_variant
            && owner_reaching_related
            && is_proximity_only(*reason)
            && !invokes_opaque_macro(&test.body)
            && !(return_admission.proximity_may_reach_owner)(test));
        // #7794: kind alone does not connect a sibling parser equality
        // to an effect in the owner reached by another test. Unknown
        // standard-method dispatch is not an observation witness. Indexed
        // implicit trait dispatch in this test retains its authority (#7820). Keep
        // token/collection confirmation and opaque macro allowances.
        let claims_candidates: Vec<OracleFact> = if matches!(
            probe.family,
            ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
        ) {
            super::owner_pin::claims_payload_eq_candidates(test)
                .into_iter()
                .filter(|candidate| (return_admission.owner_return_pin)(test, candidate))
                .collect()
        } else {
            Vec::new()
        };
        // #14968: an unconditional literal-only assertion (`assert!(true)`
        // as a top-level statement) reads nothing, so it is never credited.
        // It still counts toward the single-assertion fallback (below), except
        // for an assertion or observer that reads the owner's result, so it
        // neither hands that fallback to an unrelated sibling nor lowers a
        // reading of the owner the test has without it.
        // #15476: an unconditional assertion that compares only calls of
        // closed pure functions on literal arguments (`assert_eq!(label(0),
        // "zero")`) computes a constant, so it reads nothing either. A
        // predicate probe needs no token confirmation, so without this drop
        // such an assertion credited observe and discriminate for any owner
        // its test merely calls. The callee must keep its identity in this
        // test: no same-name import, cross-package namesake or local shadow.
        let closed_callee = |assertion: &OracleFact, path: &str| {
            let name = path.rsplit("::").next().unwrap_or(path);
            !same_name_import_defeats(test, name)
                && !cross_package_name_defeats(test, name)
                && (path != name || !test_body_shadows_owner(test, name))
                && (return_admission.closed_constant_call)(test, assertion, path)
        };
        // Only a test tied to the owner by a call, helper chain or other
        // reach relation drops a constant this way. A name-only or
        // proximity-only test keeps its listed row as before, so a finding
        // whose tests never reach the owner keeps saying so.
        let constant_only_assertion = |assertion: &OracleFact| {
            super::literal_assertion::is_unconditional_literal_only_assertion(test, assertion)
                || credits_oracle
                    && !name_only(*reason)
                    && !is_proximity_only(*reason)
                    && super::literal_assertion::is_unconditional_closed_call_assertion(
                        test,
                        assertion,
                        &|path| closed_callee(assertion, path),
                    )
        };
        let literal_only = test
            .assertions
            .iter()
            .filter(|assertion| constant_only_assertion(assertion))
            .count();
        let assertions: Vec<_> = test
            .assertions
            .iter()
            .filter(|assertion| !constant_only_assertion(assertion))
            .filter(|assertion| (return_admission.assertion_admitted)(test, assertion))
            .chain(claims_candidates.iter())
            .collect();
        let refused_here = assertions.len()
            != test.assertions.len().saturating_sub(literal_only) + claims_candidates.len();
        refused_context |= refused_here;
        if assertions.is_empty() {
            related.push(RelatedTest {
                name: test.name.clone(),
                file: test.file.clone(),
                line: test.start_line,
                oracle: None,
                oracle_kind: OracleKind::Unknown,
                oracle_strength: OracleStrength::None,
                relation_reason,
                relation_confidence,
                // A dropped literal in a test whose relation cannot credit an
                // oracle (a proximity-only test beside one that reaches the
                // owner) keeps the `no_call_path` row its assertion had.
                miss: Some(if refused_here {
                    RelatedTestMiss::AssertionNotCredited
                } else if literal_only > 0 && !credits_oracle {
                    RelatedTestMiss::NoCallPath
                } else if literal_only > 0 {
                    RelatedTestMiss::AssertionNotObserving
                } else {
                    RelatedTestMiss::NoAssertion
                }),
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            });
            continue;
        }
        // #3731 review (F11): computed once per test — whether the test's
        // own file imports the owner callee's bare name from a FOREIGN
        // path, which makes every bare-scrutinee binding in it ambiguous.
        // A `Display`/`Debug` `fmt` is never called by that bare name, so
        // `use std::fmt;` rebinds nothing the dispatch pin reads.
        let fmt_trait_owner = probe.owner.as_ref().is_some_and(|owner| {
            matches!(
                super::related_tests::impl_trait_name(&owner.0).as_deref(),
                Some("Display" | "Debug")
            ) && owner.0.ends_with("::fmt")
        });
        let import_defeats_owner = match_context
            .owner_callee
            .is_some_and(|callee| !fmt_trait_owner && same_name_import_defeats(test, callee));
        // #3731 review (G1): computed once per test — whether the test's
        // own package defines a function with the owner callee's bare name
        // while the changed owner lives in ANOTHER package, which makes the
        // bare call ambiguous across packages the same way a foreign
        // import does.
        let cross_package_defeats_owner = match_context
            .owner_callee
            .is_some_and(|callee| cross_package_name_defeats(test, callee));
        // RIPR-SPEC-0229: an arm selection is read only in a test whose every
        // mention of the owner is a direct call this module reads. A
        // `let reason = |x| ..` closure or any other local use of the name
        // may shadow the owner, so its calls say nothing about the owner.
        // A `let` bound to an owner call may carry the arm's result to the
        // expected side, so such a test confirms nothing either. A test that
        // never names the owner (it reaches it only through a wrapper) passes
        // no input to read, so its tokens confirm as before selection (#6297).
        let unfiltered_arm_selector = match_context.arm_selector;
        let arm_selector = match_context
            .arm_selector
            .filter(|selector| selector.mentioned_by(test));
        let match_context = RevealMatchContext {
            arm_selector,
            arm_inputs_readable: arm_selector.is_some_and(|selector| {
                selector.observed_inputs(test).is_some() && !selector.binds_owner_result(test)
            }),
            owner_shadowed: match_context
                .owner_callee
                .is_some_and(|owner| test_body_shadows_owner(test, owner)),
            ..match_context
        };
        // Refusing credit must not manufacture the singleton-test fallback
        // for an otherwise unrelated surviving oracle. A dropped unconditional
        // literal-only assertion (#14968) still counts, so it never hands the
        // fallback to an unrelated sibling assertion; only an assertion or
        // observer that reads the owner's result (`assert!(g(2).is_err())`,
        // `g(2).unwrap_err()`, or a read of `let r = g(2)`) gets the count the
        // test has without the literal.
        let full_assertion_count = test.assertions.len();
        let related_before = related.len();
        for assertion in assertions {
            let assertion_count = if literal_only > 0
                && super::literal_assertion::reads_owner_result(
                    &test.body,
                    assertion,
                    match_context.owner_callee,
                ) {
                full_assertion_count.saturating_sub(literal_only)
            } else {
                full_assertion_count
            };
            // #11552: per assertion, because the same proximity test may hold
            // one assertion on the owner's enum and another on a different
            // function's result of the same enum.
            let confirms_observation = confirms_observation
                && !(names_shared_variant
                    && is_proximity_only(*reason)
                    && (return_admission.assertion_pins_other_function)(test, assertion));
            // RIPR-SPEC-0231 examples 19 and 20: an inequality on the owner
            // call that excludes only a sibling variant of the changed error
            // observes the changed result, but only as `relational_check` /
            // weak (rule 1), whatever the classifier read.
            // A test-visible `macro_rules! assert_ne` (or `assert`,
            // `matches`) may check nothing, so the exclusion is credited
            // only under the shared assertion-context admission.
            let sibling_excluded =
                excludes_only_sibling_variant(
                    &match_context,
                    assertion,
                    import_defeats_owner,
                    cross_package_defeats_owner,
                ) && (return_admission.sibling_exclusion_admitted)(test, assertion);
            let excluded_sibling;
            let assertion = if sibling_excluded {
                excluded_sibling = OracleFact {
                    kind: OracleKind::RelationalCheck,
                    strength: OracleStrength::Weak,
                    ..assertion.clone()
                };
                &excluded_sibling
            } else {
                assertion
            };
            // RIPR-SPEC-0197 / RIPR-SPEC-0231 rule 10: extraction is text-only
            // and keeps `assert_ok_eq!(call, literal)` `unknown`. The owner
            // pin's verified-import decision is the only authority that
            // grades it, so the re-grade lives here, per probe, and only
            // where that decision admits it: no verified import, a refused
            // direction, a non-literal expected operand or an unestablished
            // owner call leaves the oracle `unknown`.
            let claims_graded;
            let assertion = if matches!(
                probe.family,
                ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
            ) && assertion.kind == OracleKind::Unknown
                && assertion.strength == OracleStrength::None
                && super::owner_pin::is_claims_payload_eq_text(&assertion.text)
                && (return_admission.owner_return_pin)(test, assertion)
            {
                claims_graded = OracleFact {
                    kind: OracleKind::ExactValue,
                    strength: OracleStrength::Strong,
                    ..assertion.clone()
                };
                &claims_graded
            } else {
                assertion
            };
            let implicit_observer =
                (return_admission.assertion_has_known_implicit_observer)(test, assertion);
            let effect_kind_confirms = !(is_effect_family(&probe.family)
                && owner_reaching_related
                && (is_proximity_only(*reason) || implicit_observer.is_some())
                && !invokes_opaque_macro(&test.body)
                && implicit_observer != Some(true));

            // #4478: whether this `assert_eq!` pins the owner's whole return
            // value through a call that names the owner. The owner-side and
            // test-side identity gates live in `owner_pin`; the family and
            // oracle-kind gates are checked first so the closure only runs
            // for return-value and error-path exact pins. #6692: a field of a
            // hand-written `Clone::clone`'s returned literal is pinned by
            // `assert_eq!(recv.clone(), recv)` under the same gates
            // (`OwnerReturnPin::establish_clone_field`).
            //
            // A bare `assert!` pins a bool owner's return value the same way
            // (`assert!(f(x))` is `assert_eq!(f(x), true)`), which also
            // observes a predicate that is that owner's whole tail. Its kind
            // stays the classifier's `relational_check` (RIPR-SPEC-0231);
            // only its strength relative to this probe rises. #6578: the
            // same holds for an inline expect-test comparison
            // (`expect![["5"]].assert_eq(&owner(..))`), whose kind stays
            // `snapshot` (RIPR-SPEC-0231 step 6); the pin admits no other
            // snapshot spelling.
            let owner_pinned = match probe.family {
                ProbeFamily::ReturnValue => matches!(
                    assertion.kind,
                    OracleKind::ExactValue
                        | OracleKind::ExactErrorVariant
                        | OracleKind::WholeObjectEquality
                        | OracleKind::RelationalCheck
                        | OracleKind::Snapshot
                ),
                // A changed `return Err(..);` is an `error_path` probe; its
                // pin compares the owner's whole `Err(..)` result.
                ProbeFamily::ErrorPath => matches!(assertion.kind, OracleKind::ExactErrorVariant),
                ProbeFamily::Predicate => matches!(
                    assertion.kind,
                    OracleKind::RelationalCheck | OracleKind::ExactValue
                ),
                // #7063: a field of a changed `return Err(E::V { .. })` is
                // pinned by an `exact_error_variant` `assert_eq!` whose
                // expected `Err(E::V { .. })` the owner pin's early
                // error-variant gate admits.
                ProbeFamily::FieldConstruction => matches!(
                    assertion.kind,
                    OracleKind::ExactValue
                        | OracleKind::WholeObjectEquality
                        | OracleKind::ExactErrorVariant
                ),
                _ => false,
            } && pin_strength_admits(assertion)
                && (return_admission.owner_return_pin)(test, assertion);
            let strength_raising_pin = owner_pinned
                && (matches!(assertion.kind, OracleKind::RelationalCheck)
                    || is_inline_expect_snapshot(assertion));
            let wrapper_pinned = matches!(probe.family, ProbeFamily::ReturnValue)
                && (return_admission.wrapper_return_pin)(test, assertion);
            let owner_bound = !import_defeats_owner
                && !cross_package_defeats_owner
                && !match_context.owner_shadowed
                && !bare_owner_name_tail
                && !match_context.owner_scoped_tokens.is_empty()
                && oracle_binds_sink_identity(
                    &assertion.text,
                    &test.body,
                    match_context.owner_callee,
                );
            let assertion_context = RevealMatchContext {
                arm_pattern_pinned: match_context
                    .arm_selector
                    .is_some_and(|selector| selector.pattern_pin_selects(test, assertion)),
                // A helper-lending test may never name the owner, so the
                // selector the mention filter dropped still reads its loan;
                // a table test names it and keeps the filtered selector's
                // readability gate in `has_token_match`.
                arm_lent_selected: unfiltered_arm_selector
                    .is_some_and(|selector| selector.lent_selects(test, assertion)),
                sibling_excluded,
                removed_variant_selected: match_context.removed_variant_arm.is_some_and(
                    |(variant, selector)| {
                        // The variant must sit in the compared operands, not in
                        // a diagnostic message argument.
                        let operands =
                            crate::analysis::extract::assertion_oracle_text(&assertion.text);
                        matches!(assertion.kind, OracleKind::ExactErrorVariant)
                            && !match_context.owner_shadowed
                            && operands
                                .as_deref()
                                .is_some_and(|text| contains_as_whole_word(text, variant))
                            && selector.mentioned_by(test)
                            && selector.observed_inputs(test).is_some()
                            && !selector.binds_owner_result(test)
                            && !import_defeats_owner
                            && !cross_package_defeats_owner
                            && (selector.assertion_selects(&assertion.text)
                                || selector.pattern_pin_selects(test, assertion))
                    },
                ),
                ..match_context
            };
            let (matched, mut has_token_match) = assertion_matches_probe_detail_with_literals(
                &assertion_context,
                assertion,
                assertion_count,
                import_defeats_owner,
                cross_package_defeats_owner,
                owner_pinned,
                owner_bound,
            );
            // A read of the written field collection matches the probe even
            // when it shares no name with the changed line
            // (`inv.history()` for `self.log.push(..)`).
            let field_collection_read = field_write.is_some_and(|path| {
                field_collection_observer_confirms(
                    path,
                    // Only a deleted write changes how many elements the
                    // collection holds; a changed argument does not.
                    matches!(probe.family, ProbeFamily::CallDeletion),
                    field_collection_write_appends(&probe.expression),
                    insert_key_index,
                    override_owner,
                    test,
                    assertion,
                    return_admission.getter_reads_field,
                )
            });
            // A keyed getter read (`inv.on_hand("A")`) of a map entry the
            // owner inserted under the same argument (`self.stock.insert(sku,
            // ..)` with `inv.ship("A", ..)`).
            let keyed_read = field_write
                .zip(insert_key_index)
                .is_some_and(|(path, index)| {
                    keyed_field_read_confirms(
                        path,
                        index,
                        override_owner,
                        test,
                        assertion,
                        return_admission,
                    )
                });
            // #7697: a pushed field literal is confirmed by the same
            // whole-collection comparison activation accepts, even when the
            // other operand is a collection the test built by hand.
            // Fail closed when the owner may leave before the push (#8051,
            // #8205): a test that expects the collection empty, or restates
            // what it seeded, then took the exit and never ran the literal.
            let pushed_literal_read = matches!(probe.family, ProbeFamily::FieldConstruction)
                && (!return_admission.owner_may_exit_before_probe
                    || (return_admission.successful_push_call)(test, assertion))
                && !test_is_should_panic(test)
                && (return_admission.pushed_literal_observed)(test, assertion);
            // #14407: an exact read of the plain field the changed assignment
            // writes (`self.n = 1` read as `c.n` after `c.reset()`) confirms
            // through the shared RIPR-SPEC-0228 read rule, whatever the field's
            // name length. The rule already refuses an owner that may leave
            // before the write and a default-like expected value.
            // Like the out-parameter and recording-double reads, it needs a
            // direct owner call that no import, cross-package namesake or
            // body-level shadow can redirect.
            // #15274 repro 6: a changed write that makes a call
            // (`self.bal += n.max(0);`) is a `call_deletion` probe; deleting
            // that statement leaves the field as it was, which the same read
            // rule tells apart (it refuses an expected value that restates
            // the seeded field).
            let assigned_field_read = matches!(
                probe.family,
                ProbeFamily::FieldConstruction | ProbeFamily::CallDeletion
            ) && credits_oracle
                && *reason == RelationReason::DirectOwnerCall
                && !import_defeats_owner
                && !cross_package_defeats_owner
                && !match_context.owner_shadowed
                && !test_is_should_panic(test)
                && (return_admission.assigned_field_observed)(test, assertion);
            let field_collection_read =
                field_collection_read || keyed_read || pushed_literal_read || assigned_field_read;
            let collection_argument_read =
                (return_admission.collection_argument_observed)(test, assertion);
            // RIPR-SPEC-0351: an `assert_eq!` on the local a direct owner
            // call wrote through as `&mut` reads the call's output. It is a
            // candidate oracle for any probe, and confirms observation only
            // when the changed expression itself writes through that
            // parameter (a name mention alone is not a write).
            let out_parameter = if credits_oracle
                && *reason == RelationReason::DirectOwnerCall
                && !import_defeats_owner
                && !cross_package_defeats_owner
                && !match_context.owner_shadowed
                && !test_is_should_panic(test)
            {
                (return_admission.out_parameter_read)(test, assertion)
            } else {
                None
            };
            let out_parameter_confirmed = out_parameter.as_deref().is_some_and(|parameter| {
                contains_as_whole_word(
                    &crate::analysis::extract::mask_comments_and_strings(&probe.expression),
                    parameter,
                ) && super::expression_writes_parameter(&probe.expression, parameter)
            });
            let recording_double_read = credits_oracle
                && *reason == RelationReason::DirectOwnerCall
                && !import_defeats_owner
                && !cross_package_defeats_owner
                && !match_context.owner_shadowed
                && !test_is_should_panic(test)
                && (return_admission.recording_double_observed)(test, assertion);
            let effect_receiver_read = is_effect_family(&probe.family)
                && *reason == RelationReason::DirectOwnerCall
                && !import_defeats_owner
                && !cross_package_defeats_owner
                && !match_context.owner_shadowed
                && (return_admission.effect_observer_identity)(test, assertion);
            let value_receiver_read = matches!(
                probe.family,
                ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction | ProbeFamily::Predicate
            ) && *reason == RelationReason::DirectOwnerCall
                && !import_defeats_owner
                && !cross_package_defeats_owner
                && !match_context.owner_shadowed
                && (return_admission.value_observer_identity)(test, assertion);
            // A two-version branch verdict identifies the exact assertion that
            // observes the selected call, including beside a second oracle.
            let projected_boolean_observer = !matched
                && credits_oracle
                && matches!(probe.family, ProbeFamily::Predicate)
                && *reason == RelationReason::DirectOwnerCall
                && !import_defeats_owner
                && !cross_package_defeats_owner
                && !match_context.owner_shadowed
                && !test_is_should_panic(test)
                && super::owner_pin::mapped_boolean_assertion(assertion)
                && (return_admission.primitive_bool_projected_result_identity)(test, assertion);
            let matched = matched
                || projected_boolean_observer
                || value_receiver_read
                || effect_receiver_read
                || recording_double_read
                || field_collection_read
                || collection_argument_read
                || out_parameter.is_some()
                || wrapper_pinned;
            // A bounded assertion-local implicit witness is a matching
            // observer even beside another assertion. Keep refused kind rows
            // visible without borrowing the admitted assertion's confirmation.
            let matched = matched
                || (is_effect_family(&probe.family)
                    && implicit_observer.is_some()
                    && effect_observer_confirms(assertion));
            // #15274: the short field's read on the owner's result, under the
            // same direct-call defeats as the assigned-field read above. A
            // builder override of that field is narrowed away below.
            has_token_match |= !short_record_fields.is_empty()
                && matched
                && credits_oracle
                && *reason == RelationReason::DirectOwnerCall
                && !import_defeats_owner
                && !cross_package_defeats_owner
                && !match_context.owner_shadowed
                && !test_is_should_panic(test)
                && match_context.owner_callee.is_some_and(|owner| {
                    short_record_fields.iter().any(|field| {
                        super::activation::reads_owner_result_field_value(
                            &test.body,
                            &assertion.text,
                            &format!(".{field}"),
                            owner,
                        )
                    })
                });
            // RIPR-SPEC-0040 builder override (#6613): drop the field tokens
            // the test overwrote before this assertion reads them, and ask
            // again whether anything else confirms.
            let overridden = match override_owner {
                Some(owner) if has_token_match && !override_fields.is_empty() => {
                    overridden_fields_read(test, assertion, owner, &override_fields)
                }
                _ => Vec::new(),
            };
            if !overridden.is_empty() {
                let unoverridden: Vec<String> = probe_tokens
                    .iter()
                    .filter(|token| !overridden.contains(token))
                    .cloned()
                    .collect();
                let narrowed = RevealMatchContext {
                    probe_tokens: &unoverridden,
                    ..assertion_context
                };
                let (_, narrowed_token_match) = assertion_matches_probe_detail_with_literals(
                    &narrowed,
                    assertion,
                    assertion_count,
                    import_defeats_owner,
                    cross_package_defeats_owner,
                    owner_pinned,
                    owner_bound,
                );
                override_defeated |= !narrowed_token_match;
                has_token_match = narrowed_token_match;
            }
            // #16551: drop the changed field names this assertion reads only
            // off a value the test body shows it built without the owner,
            // and ask again. A read whose value ripr cannot follow keeps its
            // credit.
            let foreign_field_reads: Vec<&String> = if has_token_match {
                match_context
                    .owner_callee
                    .map(|owner| {
                        named_literal_fields
                            .iter()
                            .filter(|field| {
                                super::activation::field_read_known_foreign(
                                    &test.body,
                                    &assertion.text,
                                    &format!(".{field}"),
                                    owner,
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            if !foreign_field_reads.is_empty() {
                let narrowed_tokens: Vec<String> = probe_tokens
                    .iter()
                    // Keep the builder-override narrowing above.
                    .filter(|token| {
                        !foreign_field_reads.contains(token) && !overridden.contains(token)
                    })
                    .cloned()
                    .collect();
                let narrowed = RevealMatchContext {
                    probe_tokens: &narrowed_tokens,
                    ..assertion_context
                };
                has_token_match = assertion_matches_probe_detail_with_literals(
                    &narrowed,
                    assertion,
                    assertion_count,
                    import_defeats_owner,
                    cross_package_defeats_owner,
                    owner_pinned,
                    owner_bound,
                )
                .1;
            }
            // RIPR-SPEC-0035 / #5830: an equality whose expected side is
            // computed through the changed owner moves with it, so it
            // neither pins the value nor confirms observation.
            // The owner symbol is `file::impl Type::name` for a method and
            // `file::name` for a free function.
            let free_owner = probe
                .owner
                .as_ref()
                .is_some_and(|symbol| !symbol.0.contains("::impl "));
            let self_computed = matched
                && match_context.owner_callee.is_some_and(|owner| {
                    expected_computed_through_owner(
                        &assertion.text,
                        owner,
                        free_owner,
                        return_admission.expected_reaches_owner,
                    ) || expected_operand_bound_to_owner(
                        &assertion.text,
                        owner,
                        free_owner,
                        &|operand| (return_admission.expected_operand_value)(test, operand),
                    ) || (field_collection_read
                        && collection_operand_reaches_owner(
                            &assertion.text,
                            owner,
                            &|operand| (return_admission.expected_operand_value)(test, operand),
                            return_admission.expected_reaches_owner,
                        ))
                });
            // #8051: when the owner may leave before its push, a test that
            // passes expecting the written collection empty took that exit,
            // so it cannot tell a deleted or changed push from a kept one.
            // Without an earlier exit the push ran, and a test that empties
            // the collection again (`add(1); remove(1)`) can still catch a
            // changed argument, so the assertion keeps its strength. Like a
            // self-computed expected value, it then neither confirms
            // observation nor pins the owner.
            let empty_after_skipped_push = matched
                && return_admission.owner_may_exit_before_probe
                && is_effect_family(&probe.family)
                && (field_write.is_some()
                    || direct_collection_mutation_receiver(&probe.expression).is_some())
                && super::propagation_witness::assertion_expects_empty_collection(&assertion.text);
            // #8205: the same cap applies when the assertion expects
            // exactly the state the test seeded before the call. The
            // skipped push never ran, so restating the pre-call state
            // passes whether or not the push exists or is correct. An
            // expectation that differs from the seeded state (including
            // the seeded state plus the pushed element) keeps its credit.
            let seeded_after_skipped_push = matched
                && return_admission.owner_may_exit_before_probe
                && is_effect_family(&probe.family)
                && match (
                    field_write,
                    direct_collection_mutation_receiver(&probe.expression),
                ) {
                    (Some(path), _) => {
                        super::propagation_witness::assertion_restates_seeded_collection(
                            &assertion.text,
                            &test.body,
                            path,
                            Some(path),
                        )
                    }
                    (None, Some(receiver)) => {
                        super::propagation_witness::assertion_restates_seeded_collection(
                            &assertion.text,
                            &test.body,
                            receiver,
                            None,
                        )
                    }
                    (None, None) => false,
                };
            // #13037 conservative heuristic: an equality of a place with a
            // copy of itself (`assert_eq!(b.0, b.0.clone())`) passes for any
            // value whose equality is reflexive and whose copy preserves it,
            // and ripr does not establish when that fails (a NaN float, a
            // hand-written `PartialEq` or `Clone`, #16227). So, like a
            // self-computed expected value, it is not credited: capped at
            // weak, never confirming. The one exception is the #6692
            // clone-field pin, which establishes the derived `PartialEq` and
            // the hand-written `clone` it tests.
            let compared_with_own_copy =
                matched && !owner_pinned && compares_value_with_its_own_copy(&assertion.text);
            let self_computed = self_computed
                || empty_after_skipped_push
                || seeded_after_skipped_push
                || compared_with_own_copy;
            // #6692: the owner pin is credited only through an assertion
            // that matched, from a test that may supply the oracle, with the
            // pin surviving the reveal-side defeats. The missing-field
            // cleanup in `ClassifiedProbeEvidence::gather` reads this.
            removed_variant_pin_credited |=
                matched && credits_oracle && assertion_context.removed_variant_selected;
            owner_pin_credited |= matched
                && credits_oracle
                && !self_computed
                && owner_return_pin_holds(
                    &match_context,
                    assertion,
                    owner_pinned,
                    import_defeats_owner,
                    cross_package_defeats_owner,
                );
            fixture_receiver_credited |= matched
                && credits_oracle
                && !self_computed
                && owner_return_pin_holds(
                    &match_context,
                    assertion,
                    owner_pinned && (return_admission.fixture_receiver_pin)(test, assertion),
                    import_defeats_owner,
                    cross_package_defeats_owner,
                );
            if matched && !credits_oracle {
                related.push(RelatedTest {
                    name: test.name.clone(),
                    file: test.file.clone(),
                    line: test.start_line,
                    oracle: Some(assertion.text.clone()),
                    oracle_kind: assertion.kind.clone(),
                    oracle_strength: self_computed_cap(
                        probe_relative_oracle_strength(&probe.family, assertion),
                        self_computed,
                    ),
                    relation_reason,
                    relation_confidence,
                    miss: Some(RelatedTestMiss::NoCallPath),
                    miss_support: None,
                    role: crate::domain::RelatedTestRole::Contributing,
                });
            } else if matched {
                let captured_log_read =
                    (return_admission.captured_log_exact_membership_confirms)(test, assertion);
                let collection_read = collection_observer_confirms(
                    &probe.expression,
                    matches!(probe.family, ProbeFamily::CallDeletion),
                    test,
                    assertion,
                );
                // #14206: a predicate probe needs no token confirmation, so
                // an exact assertion that calls the owner and then discards
                // or masks the call's value would otherwise confirm.
                // #14562: a predicate that sets one field of the owner's
                // returned record (`big: n >= 10,`) is observed only through
                // that field or the whole record.
                let owner_value_masked = predicate_family
                    && match_context.owner_callee.is_some_and(|owner| {
                        owner_field_value_flow(test, &assertion.text, owner, predicate_field)
                            == OwnerValueFlow::Masked
                    });
                let observation_confirmed = !self_computed
                    // Refusal withholds kind-only credit, not an independently
                    // confirmed token. Retain the token path's existing identity gates.
                    && (implicit_observer != Some(false)
                        || (has_token_match
                            && field_write.is_none()
                            && direct_collection_mutation_receiver(&probe.expression).is_none())
                        || field_collection_read
                        || collection_observer_confirms(
                            &probe.expression,
                            matches!(probe.family, ProbeFamily::CallDeletion),
                            test,
                            assertion,
                        ))
                    && (!confirm_required
                        || (confirms_observation
                            && (collection_observer_confirms(
                                &probe.expression,
                                // #6640: only a deleted push changes how
                                // many elements the collection holds; a
                                // changed pushed value does not, so a pure
                                // count read confirms only CallDeletion.
                                matches!(probe.family, ProbeFamily::CallDeletion),
                                test,
                                assertion,
                            ) || field_collection_read
                                || collection_argument_read
                                || out_parameter_confirmed
                                || effect_receiver_read
                                || value_receiver_read
                                || recording_double_read
                                || captured_log_read
                                || (direct_collection_mutation_receiver(&probe.expression)
                                    .is_none()
                                    && ((has_token_match && field_write.is_none())
                                        || wrapper_pinned
                                        || (!match_context.owner_shadowed
                                            && !import_defeats_owner
                                            && !cross_package_defeats_owner
                                            && (return_admission.reached_tail_pin)(
                                                test, assertion,
                                            ))
                                        || (is_effect_family(&probe.family)
                                            && effect_kind_confirms
                                            && effect_observer_confirms(assertion)
                                            && (return_admission.effect_state_carried)(
                                                test, assertion,
                                            )))))))
                    && (!return_admission.owner_return_pin_required
                        || owner_return_pin_holds(
                            &match_context,
                            assertion,
                            owner_pinned,
                            import_defeats_owner,
                            cross_package_defeats_owner,
                        ))
                    && !owner_value_masked;
                proximity_confirmation_withheld |= !confirms_observation;
                if confirm_required {
                    // Observation is confirmed when the assertion specifically
                    // references the changed sub-expression. For value families
                    // (MatchArm/ReturnValue/FieldConstruction) the only static
                    // signal is a `token_match`. For effect families
                    // (SideEffect/CallDeletion) the canonical observer is a
                    // mock/expectation/snapshot that kind-matches the seam
                    // without sharing a token, so a genuine effect observer also
                    // confirms. This prevents a real mock from being wrongly
                    // flagged `observation_unverified`, while a plain
                    // non-observing assertion (no token, no effect observer)
                    // stays unverified.
                    if !matched_any {
                        // First matching assertion: observation is unverified
                        // unless confirmed.
                        observation_unverified = !observation_confirmed;
                    } else if observation_confirmed {
                        // A later confirmed assertion clears the unverified flag.
                        observation_unverified = false;
                    }
                }
                matched_any = true;
                // #14701: `assert!(owner(..).field)` on the field this probe
                // sets is `assert_eq!(owner(..).field, true)`: its kind stays
                // `relational_check`, only its strength relative to this
                // probe rises, as the RIPR-SPEC-0197 bool owner pin's does.
                // The owner-identity defeats the owner pin applies hold
                // here too: a same-name import or a package's own `owner`
                // may be another function.
                let record_field_identity = !import_defeats_owner
                    && !cross_package_defeats_owner
                    && return_admission
                        .record_field_line
                        .is_some_and(|record| (record.pin_admitted)(test, assertion))
                    && record_field.is_some_and(|field| {
                        match_context.owner_callee.is_some_and(|owner| {
                            bool_field_assertion(test, &assertion.text, owner, field)
                        })
                    });
                let bool_field_pin =
                    matches!(assertion.kind, OracleKind::RelationalCheck) && record_field_identity;
                let mut relative_strength = if strength_raising_pin || bool_field_pin {
                    OracleStrength::Strong
                } else {
                    probe_relative_oracle_strength(&probe.family, assertion)
                };
                relative_strength = self_computed_cap(relative_strength, self_computed);
                // A call elsewhere in this test establishes reach, not what
                // this oracle reads. Bind the assertion itself to the owner's
                // result; retain the existing producer-authenticated observers.
                // The lexical binding helper is sufficient for association, but
                // not for strong identity: it does not establish binding
                // currentness after shadowing. Bound-result identity belongs
                // to the indexed producer pin below. Only a direct owner call
                // in the oracle operands can use this lexical path.
                let direct_owner_oracle = !import_defeats_owner
                    && !cross_package_defeats_owner
                    && !match_context.owner_shadowed
                    && match_context.owner_callee.is_some_and(|owner| {
                        assertion_comparison_operands(&assertion.text).is_some_and(|operands| {
                            operands.iter().any(|operand| {
                                operand_reads_owner_call(operand, owner)
                                    || (matches!(probe.family, ProbeFamily::ErrorPath)
                                        && operand
                                            .trim()
                                            .strip_suffix(".unwrap_err().kind()")
                                            .is_some_and(|call| {
                                                super::owner_pin::is_whole_free_owner_call(
                                                    call.trim(),
                                                    owner,
                                                )
                                            }))
                            })
                        }) || crate::analysis::extract::assertion_observed_operand(&assertion.text)
                            .is_some_and(|operand| operand_reads_owner_call(&operand, owner))
                    });
                let identity = (direct_owner_oracle
                    && matches!(
                        reason,
                        RelationReason::DirectOwnerCall
                            | RelationReason::HelperOwnerCall
                            | RelationReason::AssertionTargetAffinity
                            | RelationReason::OwnerNamedTest
                    ))
                    || (!import_defeats_owner
                        && !cross_package_defeats_owner
                        && !match_context.owner_shadowed
                        && matches!(
                            reason,
                            RelationReason::DirectOwnerCall
                                | RelationReason::HelperOwnerCall
                                | RelationReason::AssertionTargetAffinity
                                | RelationReason::OwnerNamedTest
                        )
                        && match_context
                            .owner_callee
                            .is_some_and(|owner| bound_result_identity(test, assertion, owner)))
                    || record_field_identity
                    // #14562 / #14701: the assertion reads the owner's record
                    // through the field this probe sets (`q.total_cents`). That
                    // is the changed sink, read on the changed field, so the
                    // read carries the identity its confirmation relies on. The
                    // kept-field rule keeps a sibling-field read masked, so a
                    // sibling field cannot be paired with the changed one.
                    || (!import_defeats_owner
                        && !cross_package_defeats_owner
                        && !match_context.owner_shadowed
                        // The reader resolves the owner call by its bare name.
                        // A method's bare name is not unique in a program -- a
                        // foreign type may carry the same method name -- so a
                        // record read through such a call cannot be
                        // attributed to this owner. A free function's bare
                        // name names one function.
                        && probe
                            .owner
                            .as_ref()
                            .is_some_and(|symbol| !symbol.0.contains("::impl "))
                        && record_field.is_some_and(|field| {
                            match_context.owner_callee.is_some_and(|owner| {
                                owner_field_value_flow(
                                    test,
                                    &assertion.text,
                                    owner,
                                    Some(field),
                                ) == OwnerValueFlow::Reaches
                            })
                        }))
                    || owner_return_pin_holds(
                        &assertion_context,
                        assertion,
                        owner_pinned,
                        import_defeats_owner,
                        cross_package_defeats_owner,
                    )
                    || wrapper_pinned
                    || projected_boolean_observer
                    || (return_admission.primitive_bool_projected_result_identity)(test, assertion)
                    || (matches!(probe.family, ProbeFamily::Predicate)
                        && (return_admission.wrapper_return_pin)(test, assertion))
                    || implicit_observer == Some(true)
                    || recording_double_read
                    || field_collection_read
                    || collection_argument_read
                    || out_parameter_confirmed
                    || captured_log_read
                    || collection_read
                    || effect_receiver_read
                    || value_receiver_read
                    // The canonical chain-entry pin authenticates this exact
                    // helper-result operand. Arm selection and observation
                    // confirmation remain independently required above. A
                    // coarse same-file relation is not itself identity, but
                    // does not defeat an independently established entry pin.
                    || (matches!(probe.family, ProbeFamily::MatchArm | ProbeFamily::Predicate)
                        && (return_admission.value_observer_identity)(test, assertion))
                    || producer_owned_result_identity(
                        &assertion_context,
                        assertion,
                        import_defeats_owner,
                        cross_package_defeats_owner,
                    )
                    // #13037: the reached-tail pin folds the one compared
                    // owner call, bare or through the established own-crate
                    // path, on a uniquely named owner. That is this
                    // assertion's operand, so the pin carries its identity
                    // under the same defeats that gate its confirmation.
                    || (!match_context.owner_shadowed
                        && !import_defeats_owner
                        && !cross_package_defeats_owner
                        && (return_admission.reached_tail_pin)(test, assertion))
                    // RIPR-SPEC-0094 (#6297, #7063): a test related only by
                    // file or module proximity that calls something the index
                    // shows may run the owner keeps the sink identity its
                    // confirmation already relies on. Proximity with no reach
                    // evidence stays unresolved.
                    || (is_proximity_only(*reason)
                        && (return_admission.proximity_may_reach_owner)(test));
                // #14206: relative to this probe, an assertion that drops the
                // owner call's value is no stronger than a smoke check.
                if owner_value_masked && relative_strength.rank() > OracleStrength::Weak.rank() {
                    relative_strength = OracleStrength::Weak;
                }
                // Keep strength, kind, and confirmation on one assertion.
                // An equally strong confirmed oracle wins over an unrelated
                // one regardless of encounter order; a weaker oracle cannot.
                if relative_strength.rank() > strongest.rank()
                    || (relative_strength.rank() == strongest.rank()
                        && observation_confirmed
                        && (!strongest_observation_confirmed || (identity && !strongest_identity)))
                {
                    strongest = relative_strength.clone();
                    strongest_kind = assertion.kind.clone();
                    strongest_proximity_only = is_proximity_only(*reason);
                    strongest_observation_confirmed = observation_confirmed;
                    strongest_identity = identity;
                    strongest_reason = Some(*reason);
                    strongest_owner_value_masked = owner_value_masked;
                }
                related.push(RelatedTest {
                    name: test.name.clone(),
                    file: test.file.clone(),
                    line: test.start_line,
                    oracle: Some(assertion.text.clone()),
                    oracle_kind: assertion.kind.clone(),
                    oracle_strength: relative_strength,
                    relation_reason,
                    relation_confidence,
                    miss: (owner_value_masked
                        || ((!effect_kind_confirms || return_admission.owner_return_pin_required)
                            && !observation_confirmed
                            && (return_admission.owner_return_pin_required
                                || effect_observer_confirms(assertion)
                                || implicit_observer == Some(false))))
                    .then_some(RelatedTestMiss::ObservationUnconfirmed),
                    miss_support: None,
                    role: crate::domain::RelatedTestRole::Contributing,
                });
            }
        }
        if related.len() == related_before {
            // #5344/#5329: a test ripr examined stays listed even when none of
            // its assertions apply, so a finding that says related tests were
            // found names them and says why each one misses. The first
            // assertion is kept as the row's text so a reader can check the
            // claim; its kind is `unknown` and strength `none` because it
            // supplies no oracle.
            // Listing it changes no stage or class: those are decided above
            // from `matched_any`, `strongest` and the refusal flag.
            let first = (!refused_here).then(|| test.assertions.first()).flatten();
            related.push(RelatedTest {
                name: test.name.clone(),
                file: test.file.clone(),
                line: test.start_line,
                oracle: first.map(|assertion| assertion.text.clone()),
                // Kind stays `unknown`: a finding-level oracle summary must
                // not report the shape of an assertion that matched nothing.
                oracle_kind: OracleKind::Unknown,
                oracle_strength: OracleStrength::None,
                relation_reason,
                relation_confidence,
                miss: Some(if refused_here {
                    RelatedTestMiss::AssertionNotCredited
                } else {
                    RelatedTestMiss::AssertionNotObserving
                }),
                miss_support: None,
                // A refusal row was part of the legacy oracle-row set; only a
                // test whose assertions matched nothing is examined-only.
                role: if refused_here {
                    crate::domain::RelatedTestRole::Contributing
                } else {
                    crate::domain::RelatedTestRole::ExaminedOnly
                },
            });
        }
    }

    RevealAssertionAnalysis {
        related,
        strongest,
        strongest_kind,
        strongest_proximity_only,
        strongest_observation_confirmed,
        strongest_identity,
        strongest_reason,
        matched_any,
        owner_pin_credited,
        removed_variant_pin_credited,
        fixture_receiver_credited,
        refused_context,
        observation_unverified,
        proximity_confirmation_withheld,
        strongest_owner_value_masked,
        override_defeated,
    }
}

/// #7063: the last two segments of an error variant path, as the
/// `ErrVariant` owner pin reads them: `crate::ConfigError::MissingEquals`
/// and `ConfigError::MissingEquals` name the same variant.
fn variant_key(path: &str) -> (&str, &str) {
    let mut segments = path.rsplit("::").map(str::trim);
    let variant = segments.next().unwrap_or_default();
    (segments.next().unwrap_or_default(), variant)
}

/// Extracts the variant path from a changed expression that constructs an
/// exact error variant.
///
/// For `return Err(CalcError::TooLarge);` → `Some("CalcError::TooLarge")`.
/// For `let d = digit(c).ok_or(CalcError::TooLarge)?;` → the same (#6695).
/// For `return Err(anyhow!("..."));` → `None` (no qualified variant).
///
/// Used by RIPR-SPEC-0106 (Part B) to restrict assertion matching to the
/// changed expression's specific variant (the final segment), preventing
/// sibling-variant over-credit. The identity comes from the shared
/// `changed_error_variant` owner that repo mode reads too.
fn error_path_variant_path(expression: &str) -> Option<String> {
    let variant_path = super::text::changed_error_variant(expression)?;
    // The final component after the last `::` must read as a variant.
    let last = variant_path.rsplit("::").next()?;
    last.chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_uppercase())
        .then_some(variant_path)
}

/// Whether an assertion names the changed error's enum only through
/// SIBLING variants (RIPR-SPEC-0106 Part B, PR #6786 review): it spells at
/// least one `<qualifier>::<Variant>` path, and no such path ends in the
/// changed `variant`. `assert!(matches!(e, PayError::Limit))` against a
/// changed `Err(PayError::Insufficient)` shares the `PayError` token with
/// the changed line, but that qualifier is common to every variant and pins
/// a different error; it is not an observation of the changed one.
/// String and comment contents are masked, so a message naming a path is
/// not an assertion of it. A text that never spells the qualifier as a
/// path is not decided here.
fn names_only_sibling_variants(text: &str, qualifier: &str, variant: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut named_any = false;
    let mut start = 0;
    while let Some(found) = masked[start..].find(qualifier) {
        let at = start + found;
        start = at + qualifier.len();
        if at > 0 && is_ident(bytes[at - 1]) {
            continue;
        }
        let Some(rest) = masked[start..].trim_start().strip_prefix("::") else {
            continue;
        };
        let rest = rest.trim_start();
        let segment_len = rest.bytes().take_while(|byte| is_ident(*byte)).count();
        if segment_len == 0 {
            continue;
        }
        if &rest[..segment_len] == variant {
            return false;
        }
        named_any = true;
    }
    named_any
}

/// RIPR-SPEC-0231 examples 19 and 20: `assert_ne!(owner(..), Err(E::Bad))`
/// or `assert!(!matches!(owner(..), Err(E::Bad)))` against a changed
/// `Err(E::Big)`. The assertion names the changed error's enum only through
/// a sibling variant, but it excludes that sibling from the owner's own
/// result, so a change that returned the sibling would fail it: it observes
/// the result, weakly. One compared operand (or the whole `matches!`
/// scrutinee) must be a bare call to the owner, with no foreign import,
/// nested `fn` or local binding making that call ambiguous, and the negated
/// `matches!` must be the whole condition with an unguarded pattern. An
/// inequality on any other value shares only the enum qualifier and stays
/// refused.
fn excludes_only_sibling_variant(
    context: &RevealMatchContext,
    assertion: &OracleFact,
    import_defeats_owner: bool,
    cross_package_defeats_owner: bool,
) -> bool {
    let (Some(variant), Some(qualifier), Some(owner)) = (
        context.error_construction_variant,
        context.error_construction_qualifier,
        context.owner_callee,
    ) else {
        return false;
    };
    if import_defeats_owner || cross_package_defeats_owner || context.owner_shadowed {
        return false;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(&assertion.text);
    let statement = masked.trim();
    let statement = statement.strip_suffix(';').unwrap_or(statement).trim_end();
    let excluded = if let Some(rest) = statement.strip_prefix("assert_ne!") {
        // The message arguments after the two operands never decide it.
        let operands = macro_arguments(rest);
        match operands.as_slice() {
            [left, right, ..] if is_whole_owner_call(left, owner) => Some(*right),
            [left, right, ..] if is_whole_owner_call(right, owner) => Some(*left),
            _ => None,
        }
    } else if let Some(rest) = statement.strip_prefix("assert!") {
        // The negated `matches!` must be the whole condition (no `||`,
        // `^` or other operand beside it) with an unguarded pattern.
        macro_arguments(rest)
            .first()
            .and_then(|condition| condition.strip_prefix('!'))
            .and_then(|negated| negated.trim_start().strip_prefix("matches!"))
            .and_then(|rest| match macro_arguments(rest).as_slice() {
                [scrutinee, pattern]
                    if is_whole_owner_call(scrutinee, owner) && !has_word(pattern, "if") =>
                {
                    Some(*pattern)
                }
                _ => None,
            })
    } else {
        None
    };
    excluded.is_some_and(|excluded| names_only_sibling_variants(excluded, qualifier, variant))
}

/// The trimmed top-level comma-separated arguments of a macro call whose
/// parenthesised arguments are all of `rest` (`(a, f(b, c))`), or nothing
/// when `rest` is not exactly one balanced group.
pub(super) fn macro_arguments(rest: &str) -> Vec<&str> {
    let rest = rest.trim();
    if !rest.starts_with('(') || group_end(rest, 0) != Some(rest.len() - 1) {
        return Vec::new();
    }
    let inner = &rest[1..rest.len() - 1];
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    for (at, byte) in inner.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(inner[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    let last = inner[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// Whether `operand` is exactly one bare call `owner(..)`: not a path
/// segment, method, nested argument or larger expression.
/// Whether an assertion operand is a test local bound from a direct owner
/// call and never rebound before the assertion: `let amount = tax(1250);`
/// then `assert_eq!(amount, 100)` reads the owner's result through the
/// binding, which is sink-level identity for that assertion. Fail closed:
/// a second binding of the name, an assignment to it, a binding after the
/// assertion, or a right-hand side that is not a whole owner call refuses.
fn bound_result_identity(test: &TestSummary, assertion: &OracleFact, owner: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    let Some(assertion_at) = masked.find(assertion.text.trim()) else {
        return false;
    };
    let mut operands: Vec<String> = assertion_comparison_operands(&assertion.text)
        .map(|pair| {
            pair.iter()
                .map(|operand| operand.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    if let Some(observed) = crate::analysis::extract::assertion_observed_operand(&assertion.text) {
        operands.push(observed.trim().to_string());
    }
    operands.iter().any(|operand| {
        let name = operand.as_str();
        if name.is_empty()
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            || name.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        {
            return false;
        }
        let mut binding_rhs: Option<&str> = None;
        let mut search_from = 0usize;
        while let Some(relative) = masked[search_from..].find("let ") {
            let start = search_from + relative;
            if start >= assertion_at {
                break;
            }
            let rest = masked[start + 4..].trim_start();
            let rest = rest.strip_prefix("mut ").unwrap_or(rest);
            let name_end = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .unwrap_or(rest.len());
            if &rest[..name_end] == name {
                if binding_rhs.is_some() {
                    return false;
                }
                let Some(equals) = rest.find('=') else {
                    return false;
                };
                if rest[..equals].contains("==") {
                    return false;
                }
                let rhs = rest[equals + 1..].trim_start();
                binding_rhs = Some(rhs);
            }
            search_from = start + 4;
        }
        let Some(rhs) = binding_rhs else {
            return false;
        };
        let rhs = rhs.split(';').next().unwrap_or(rhs).trim();
        if !operand_reads_owner_call(rhs, owner) {
            return false;
        }
        // No assignment to the name between its binding and the assertion
        // rebinds it: a `<name> =` word occurrence that is not the binding's
        // own `let` and not an `==` comparison refuses.
        let mut scan_from = 0usize;
        while let Some(relative) = masked[scan_from..assertion_at].find(name) {
            let at = scan_from + relative;
            let before_ok = at == 0
                || !(masked.as_bytes()[at - 1].is_ascii_alphanumeric()
                    || masked.as_bytes()[at - 1] == b'_');
            let after = masked[at + name.len()..assertion_at].trim_start();
            let statement_start = masked[..at]
                .rfind([';', '{', '}'])
                .map_or(0, |index| index + 1);
            if before_ok
                && after.starts_with('=')
                && !after[1..].starts_with('=')
                && !masked[statement_start..at].contains("let ")
            {
                return false;
            }
            scan_from = at + name.len();
        }
        true
    })
}

fn is_whole_owner_call(operand: &str, owner: &str) -> bool {
    operand.strip_prefix(owner).is_some_and(|rest| {
        let rest = rest.trim_start();
        rest.starts_with('(') && group_end(rest, 0) == Some(rest.len() - 1)
    })
}

/// Whether the operand reads the owner call's result: the call itself, an
/// exact comparison over it, or a `matches!` scrutinee over it.
///
/// #12010: the sink-level evidence check must read the expression the oracle
/// strength reads. A path-qualified free call (`crate::owner(..)`) names the
/// owner whole, and a comparison over the call (`owner(..) == value`) or a
/// `matches!` scrutinee observes the call's result, so each keeps the
/// identity its strength earned (#16296, RIPR-SPEC-0231). A nested call, a
/// method call and an associated call stay refused: the owner-pin machinery
/// reads those shapes, not this one.
fn operand_reads_owner_call(operand: &str, owner: &str) -> bool {
    let operand = operand.trim();
    if super::owner_pin::is_whole_free_owner_call(operand, owner) {
        return true;
    }
    // #14206: a method on the owner's result carries the owner's value, so
    // the assertion observes the owner the way the call itself does.
    if operand_reads_owner_result_method(operand, owner) {
        return true;
    }
    if let Some((left, right)) = super::activation::comparison_operands(operand) {
        return super::owner_pin::is_whole_free_owner_call(left.trim(), owner)
            || super::owner_pin::is_whole_free_owner_call(right.trim(), owner);
    }
    // The repo's own `matches!` reader sees through the comments, the group
    // and the block that hold the operand, and reads the standard library's
    // rooted spelling, so this reader and the strength reader read the same
    // invocation (#16290).
    crate::analysis::extract::complete_macro_arguments(
        crate::analysis::extract::transparent_operand(operand),
        "matches!",
    )
    .and_then(|arguments| arguments.first().cloned())
    .is_some_and(|scrutinee| super::owner_pin::is_whole_free_owner_call(scrutinee.trim(), owner))
}

/// Whether the operand reads the owner's result through a method call on that
/// result: `owner(..).method(..)`.
///
/// #14206: RIPR-SPEC-0094 lists a method of the owner's result among the
/// shapes that carry the owner's value, so the assertion observes the owner.
/// The method's receiver must be the WHOLE owner call: a method named after
/// the owner on another receiver (`order.owner(..)`) and an associated call
/// (`Type::owner(..)`) stay refused.
fn operand_reads_owner_result_method(operand: &str, owner: &str) -> bool {
    let operand = operand.trim();
    let Some(dot) = first_top_level_dot(operand) else {
        return false;
    };
    let base = operand[..dot].trim();
    let rest = operand[dot..].trim_start();
    rest.starts_with('.') && super::owner_pin::is_whole_free_owner_call(base, owner)
}

/// The offset of the first `.` that separates a receiver from a method call.
fn first_top_level_dot(operand: &str) -> Option<usize> {
    let bytes = operand.as_bytes();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'.' if depth == 0 && bytes.get(index + 1) != Some(&b'.') => {
                return Some(index);
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(|part| part == word)
}

/// Whether the test body defines a nested `fn <owner>` or binds a local
/// named `owner` anywhere, under either shadow authority. Conservative: a
/// binding after the assertion also refuses the sibling exclusion.
pub(super) fn test_body_shadows_owner(test: &TestSummary, owner: &str) -> bool {
    use crate::analysis::extract::ShadowAuthority;
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    ShadowAuthority::LexicalMaskedBody.body_shadows_callee_at_line(&masked, owner, usize::MAX)
        || ShadowAuthority::ParserBodyFacts {
            nested_fn_names: &test.nested_fn_names,
            let_bindings: &test.let_bindings,
        }
        .body_shadows_callee_at_line("", owner, usize::MAX)
}

/// Whether an assertion observes an error at all: a typed error oracle, a
/// guarded `Result` match, or an identifier that names an error or a panic
/// (`Err`, `ParseError`, `unwrap_err`, `is_err`, `err`, `should_panic`).
/// Deliberately lenient on trailing error tokens: it only decides whether a
/// token overlap may count as observing a changed error path, never whether
/// the oracle is strong. A leading or middle error lexeme in a compound
/// identifier (`error_count`, `nonerror`) is not an observer (#5255). Sibling ErrorPath
/// confirmation sites do not scan identifier lexemes: diagnostic stripping,
/// guarded owner-result matches, and exact-variant pins are independent of
/// this gate.
fn assertion_observes_error(assertion: &OracleFact) -> bool {
    if matches!(
        assertion.kind,
        OracleKind::ExactErrorVariant | OracleKind::BroadError | OracleKind::GuardedResultMatch
    ) {
        return true;
    }
    // Split raw identifiers here: the shared token extractor drops `Err`
    // and `is_err` as assertion noise, and they are exactly the signal.
    crate::analysis::extract::mask_comments_and_strings(&assertion.text)
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(identifier_names_error_observer)
}

/// Trailing `err`/`error` on a real token boundary (or a panic token) names
/// an error observer. `ends_with("error")` would credit `nonerror`;
/// any-segment matching would credit `error_count`.
fn identifier_names_error_observer(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if lower.contains("panic") {
        return true;
    }
    let last = lower.rsplit('_').next();
    last == Some("err") || last == Some("error") || token.ends_with("Error")
}

/// Probe-side matching inputs shared by every assertion of one probe
/// (grouped so the per-assertion matcher stays under the argument limit).
struct RevealMatchContext<'a> {
    probe_tokens: &'a [String],
    /// ReturnValue lexical confirmation only; association uses all probe tokens.
    confirmation_tokens: Option<&'a [String]>,
    effect_literals: &'a [String],
    match_arm_variants: &'a [String],
    match_arm_literals: &'a [String],
    /// True when the parser-owned arm pattern carries a guard. This slice
    /// fails closed until the observed input can be shown to satisfy it.
    match_arm_guarded: bool,
    error_construction_variant: Option<&'a str>,
    /// The enum segment of the changed error path (`PayError`), when the
    /// path is qualified. Gates sibling-variant pins of any oracle kind.
    error_construction_qualifier: Option<&'a str>,
    family: &'a ProbeFamily,
    /// `true` only for #3700 wrapper error seams: the changed expression is a
    /// `map_err` conversion with no parseable variant, so the variant
    /// binding is not statically establishable and nothing may confirm
    /// observation through lexical matching.
    wrapper_seam: bool,
    /// #3709: the changed owner's bare function name, when the probe has
    /// one. A guarded Result match whose scrutinee directly calls this
    /// callee observes the owner's returned `Result` — the exact sink for
    /// the value/error families — without any changed-line token overlap.
    owner_callee: Option<&'a str>,
    /// RIPR-SPEC-0229: the changed arm's pattern and the owner-call input
    /// position its `match` reads, when established. An assertion whose
    /// compared operand is a direct owner call passing an input that
    /// selects this arm confirms observation of the arm; once established,
    /// selection is the only confirmation (selection outranks tokens).
    arm_selector: Option<&'a ArmSelector>,
    /// RIPR-SPEC-0229: whether the current test's every owner mention is a
    /// direct call the selector reads. A `let reason = |x| ..` closure or
    /// any other local use of the name may shadow the owner.
    arm_inputs_readable: bool,
    /// RIPR-SPEC-0229 (#6616): the current assertion is an admitted exact
    /// pattern pin (a verified local `assert_matches!`) whose value
    /// operand is a direct owner call selecting the arm.
    arm_pattern_pinned: bool,
    /// RIPR-SPEC-0229 decisions 5 and 7: an input lent to the owner call in
    /// the current assertion selects the arm, either from an eager call of
    /// the check helper (#6482) it is borrowed from or from a row of the
    /// constant-row table (#5328) it loops over.
    arm_lent_selected: bool,
    /// The changed arm's value is consumed (`.map_err(..)`, a `let` that is
    /// not returned bare) before it is the owner's return value, so no
    /// assertion about the owner's result confirms this arm (#12143).
    arm_result_remapped: bool,
    /// Probe tokens that name a binding only the owner holds (a parameter
    /// or `let` local) on a value probe. They confirm observation only in
    /// an assertion that calls the owner; anywhere else the shared name is
    /// coincidence (#5830).
    owner_scoped_tokens: &'a [String],
    /// Whether the current test's body defines or binds a local under the
    /// owner's bare name, so a bare call to it may not reach the owner
    /// (RIPR-SPEC-0231 sibling exclusion).
    owner_shadowed: bool,
    /// Whether the current assertion is an admitted RIPR-SPEC-0231
    /// sibling exclusion on the owner call (`excludes_only_sibling_variant`
    /// under standard macro bindings), decided once per assertion.
    sibling_excluded: bool,
    /// Returned closures require an admitted application pin before any
    /// lexical fallback, even when numeric/type establishment refuses.
    /// #7063: the changed error construction carries a payload
    /// (`Err(E::V { line: n })`) and the change may be confined to it: the
    /// paired old text constructs the same variant, or there is none. A
    /// variant-only oracle (`matches!(r, Err(E::V { .. }))`) cannot see a
    /// payload change, so a value or error probe confirms observation only
    /// through the owner-return pin, a whole-value equality tied to the
    /// owner call (RIPR-SPEC-0197 "Early error-variant pins").
    owner_pin_required: bool,
    /// #12110: for an `error_path` probe on a whole match arm whose change
    /// replaced one error variant with another, the removed variant's bare
    /// name and the selector for the changed arm. A test that pins the
    /// removed variant on an owner call whose input selects this arm fails
    /// once the arm yields the new variant, so it discriminates the change.
    removed_variant_arm: Option<(&'a str, &'a ArmSelector)>,
    /// #12110: the current assertion is an exact pin of the removed variant
    /// on an owner call whose input selects the changed arm.
    removed_variant_selected: bool,
}

/// The field a `field_construction` expression assigns: the identifier
/// before a single `:` (`total: a + b`), or the whole shorthand
/// identifier (`storage,`).
/// The `(field, initializer)` pairs a probe on a struct literal expression
/// changed, when the diff touched only some of its fields
/// ([`changed_struct_literal_fields`]).
fn changed_literal_fields(probe: &Probe) -> Option<Vec<(String, String)>> {
    let before = probe.before.as_deref()?;
    let names = changed_struct_literal_fields(before, &probe.expression)?;
    let after = struct_literal_field_texts(&probe.expression);
    Some(
        after
            .into_iter()
            .filter(|(name, _)| names.contains(name))
            .collect(),
    )
}

/// #14562: the field a predicate probe's source line initializes, when that
/// line is exactly `name: <predicate>,` (or without the comma) in a record
/// literal and `<predicate>` is the probe's expression.
pub(in crate::analysis) fn predicate_initialized_field<'a>(
    line: &'a str,
    expression: &str,
) -> Option<&'a str> {
    let line = line.trim();
    let line = line.strip_suffix(',').unwrap_or(line).trim_end();
    let colon = line.find(':')?;
    let rest = &line[colon + 1..];
    if rest.starts_with(':') || rest.trim() != expression.trim() {
        return None;
    }
    let name = line[..colon].trim();
    (!name.is_empty()
        && name.bytes().all(is_ident_byte)
        && !name.starts_with(|first: char| first.is_ascii_digit()))
    .then_some(name)
}

/// #14562: whether the owner `body` (from its `fn` token) declares a plain
/// named return type (`-> Opts`, `-> crate::Opts`, `-> Self`) and builds a
/// literal of it (`Opts {` or `Self {`). Only then does a predicate that sets
/// one field of a literal there set a field of the returned record. A
/// generic, reference, tuple, collection or `impl` return keeps the plain
/// #14206 reading.
pub(in crate::analysis) fn owner_returns_record(body: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    let Some(open) = masked.find('{') else {
        return false;
    };
    let header = &masked[..open];
    let Some(arrow) = header.find("->") else {
        return false;
    };
    let returned = header[arrow + 2..].trim();
    let returned = returned
        .find(" where")
        .map_or(returned, |at| returned[..at].trim_end());
    if returned.is_empty()
        || !returned
            .bytes()
            .all(|byte| is_ident_byte(byte) || byte == b':')
    {
        return false;
    }
    let Some(name) = returned.rsplit("::").next().filter(|name| {
        name.starts_with(|first: char| first.is_ascii_uppercase())
            && name.bytes().all(is_ident_byte)
    }) else {
        return false;
    };
    let rest = &masked[open..];
    [name, "Self"].iter().any(|literal| {
        rest.match_indices(literal).any(|(at, _)| {
            let before = at
                .checked_sub(1)
                .and_then(|index| rest.as_bytes().get(index));
            !before.is_some_and(|byte| is_ident_byte(*byte))
                && rest[at + literal.len()..].trim_start().starts_with('{')
        })
    })
}

pub(super) fn constructed_field_name(expression: &str) -> Option<&str> {
    let expression = expression.trim().trim_end_matches(',').trim();
    let head = match expression.find(':') {
        Some(colon) if !expression[colon + 1..].starts_with(':') => &expression[..colon],
        Some(_) => return None,
        None => expression,
    };
    let head = head.trim();
    (!head.is_empty() && head.bytes().all(is_ident_byte)).then_some(head)
}

/// True when `text`, comments and strings masked, calls `name`: the whole
/// word followed by `(` or a turbofish, as `name(..)`, `recv.name(..)` or
/// `Path::name(..)`.
fn text_calls(text: &str, name: &str) -> bool {
    called_names(text).iter().any(|called| called == name)
}

/// Whether `text` calls the owner `owner`. A free-function owner is never
/// called as `recv.owner(..)`, so a text whose only mentions of its name are
/// receiver calls (`expected.to_string()` beside a free `to_string(..)`) calls
/// some other function of that name (#9329).
fn calls_owner(text: &str, owner: &str, free_owner: bool) -> bool {
    text_calls(text, owner)
        && !(free_owner && super::helper_transfer::mentions_only_as_receiver_call(text, owner))
}

/// Every identifier `text` calls (comments and strings masked), excluding
/// macro invocations: the word immediately before `(` or `::<`.
pub(in crate::analysis::classify) fn called_names(text: &str) -> Vec<String> {
    called_paths(text)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

fn is_called_path_ident_byte(byte: u8) -> bool {
    !byte.is_ascii() || is_ident_byte(byte)
}

fn is_called_path_ident_start_byte(byte: u8) -> bool {
    !byte.is_ascii() || byte.is_ascii_alphabetic() || byte == b'_'
}

/// Last path segment of `path`, treating non-ASCII characters as identifier
/// characters so a name such as `módulo` is not cut at `ó`. `rfind` yields
/// a character start; skip that whole character rather than one byte.
fn last_called_path_segment(path: &str) -> &str {
    let path = path.trim_end();
    let begin = path
        .rfind(|ch: char| ch.is_ascii() && !(ch.is_ascii_alphanumeric() || ch == '_'))
        .map_or(0, |at| {
            at + path[at..].chars().next().map_or(1, char::len_utf8)
        });
    path.get(begin..).unwrap_or("")
}

/// Every call in `text` as (named type, identifier): the type is the
/// upper-case path segment directly before the identifier (`Money` in
/// `Money::new(8)`), and `None` for a bare call, a method call, a module
/// path or `Self::`, whose callee the text alone does not tie to a type.
fn called_paths(text: &str) -> Vec<(Option<String>, String)> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let mut names = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if !is_called_path_ident_start_byte(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_called_path_ident_byte(bytes[index]) {
            index += 1;
        }
        let preceded_by_ident = start > 0 && is_called_path_ident_byte(bytes[start - 1]);
        let rest = masked[index..].trim_start();
        if !preceded_by_ident && (rest.starts_with('(') || rest.starts_with("::<")) {
            let qualifier = masked[..start]
                .trim_end()
                .strip_suffix("::")
                .map(last_called_path_segment)
                .filter(|segment| {
                    *segment != "Self" && segment.starts_with(|ch: char| ch.is_ascii_uppercase())
                })
                .map(str::to_string);
            names.push((qualifier, masked[start..index].to_string()));
        }
    }
    names
}

#[cfg(kani)]
mod kani_proofs;

/// True when an equality assertion compares one stable value read with a copy
/// of itself (#13037): both operands are the same place (a binding with
/// optional field or tuple-index projections, `b.0`, `cfg.limits.max`), each
/// with at most a leading borrow and trailing `.clone()`, `.to_owned()` or
/// `.to_vec()` calls. Such an assertion passes for any value with reflexive,
/// copy-preserving equality; ripr does not credit it as a discriminator, a
/// conservative reading that underclaims a NaN float or a hand-written
/// `PartialEq`/`Clone` (#16227). Anything else is not read as a self-comparison: an operand with
/// a call (`counter.next()` runs twice and can observe a state change), a
/// literal (`render("a b")` and `render("ab")` differ), an index, a macro or an
/// operator. An exact self-comparison (`assert_eq!(x, x)`) is already a weak
/// relation at extraction (RIPR-SPEC-0231 step 3); this reads the copy forms
/// relative to a probe, so the #6692 clone-field pin can still admit them.
pub(crate) fn compares_value_with_its_own_copy(assertion: &str) -> bool {
    fn place(operand: &str) -> Option<String> {
        // #16154 review: spacing is not part of a place (`b.0.clone ()`,
        // `b . 0`), but two words in a row are (`&mut x`), so those refuse.
        let tokens: Vec<&str> = operand.split_whitespace().collect();
        let word_edge = |ch: Option<char>| ch.is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
        if tokens
            .windows(2)
            .any(|pair| word_edge(pair[0].chars().last()) && word_edge(pair[1].chars().next()))
        {
            return None;
        }
        let joined = tokens.concat();
        let mut text = joined.as_str();
        loop {
            let before = text.len();
            text = text.strip_prefix('&').unwrap_or(text).trim_start();
            for suffix in [".clone()", ".to_owned()", ".to_vec()"] {
                text = text.strip_suffix(suffix).unwrap_or(text).trim_end();
            }
            if text.len() == before {
                break;
            }
        }
        let identifier = |segment: &str| {
            segment
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
                && segment.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
        };
        let segments: Vec<&str> = text.split('.').map(str::trim).collect();
        let (root, projections) = segments.split_first()?;
        (identifier(root)
            && projections.iter().all(|segment| {
                identifier(segment)
                    || (!segment.is_empty() && segment.chars().all(|ch| ch.is_ascii_digit()))
            }))
        .then(|| segments.join("."))
    }
    equality_operands(&with_parenthesized_equality_macro(assertion)).is_some_and(|[left, right]| {
        place(&left).is_some_and(|left| place(&right).is_some_and(|right| left == right))
    })
}

/// #16154 review: `assert_eq![a, b]` and `assert_eq!{a, b}` are the same
/// macro call as `assert_eq!(a, b)`, but the operand reader only reads the
/// parenthesized form. Rewrites the delimiters of a whole-statement
/// `assert_eq!`/`debug_assert_eq!` call; any other text is returned unchanged,
/// which keeps the self-comparison reading as conservative as before.
fn with_parenthesized_equality_macro(assertion: &str) -> String {
    let trimmed = assertion.trim();
    let body = trimmed.strip_suffix(';').unwrap_or(trimmed).trim_end();
    for name in ["debug_assert_eq!", "assert_eq!"] {
        let Some(rest) = body.strip_prefix(name) else {
            continue;
        };
        let rest = rest.trim_start();
        for (open, close) in [('[', ']'), ('{', '}')] {
            if let Some(inner) = rest
                .strip_prefix(open)
                .and_then(|rest| rest.strip_suffix(close))
            {
                return format!("{name}({inner})");
            }
        }
    }
    assertion.to_string()
}

/// A self-computed assertion's probe-relative strength is at most `weak`.
fn self_computed_cap(strength: OracleStrength, self_computed: bool) -> OracleStrength {
    if self_computed && strength.rank() > OracleStrength::Weak.rank() {
        OracleStrength::Weak
    } else {
        strength
    }
}

/// The two compared operands of an equality assertion. RIPR-SPEC-0197:
/// `assert!(a == b)` and its Err-return guard twin compare the same
/// operands an `assert_eq!` would. Selected the way the pin selects (#7094
/// follow-up): a guard reads its condition and a plain `assert!` its
/// comparison, so an `assert_eq!` spelled in a message, comment or guard
/// body cannot switch the reader.
pub(in crate::analysis::classify) fn equality_operands(text: &str) -> Option<[String; 2]> {
    let reads_equality = crate::analysis::extract::err_return_guard_twin(text).is_some()
        || super::owner_pin::is_plain_macro(text, "assert");
    if !reads_equality && text.contains("assert_eq!") {
        assertion_comparison_operands(text).map(|operands| operands.map(str::to_string))
    } else {
        super::owner_pin::equality_condition_operands(text)
    }
}

/// RIPR-SPEC-0035: an equality whose one side calls the owner and whose
/// other side names a binding or constant holding an owner value
/// (`const EXPECTED: u32 = quota(2); assert_eq!(quota(2), EXPECTED)`). The
/// name's value is judged as if written in place, by the rule
/// [`expected_computed_through_owner`] applies when both sides call the
/// owner: a value that differs outside its owner calls (`let want =
/// v.len();` against `my_vec.len()`) still pins the owner.
fn expected_operand_bound_to_owner(
    text: &str,
    owner: &str,
    free_owner: bool,
    operand_value: &dyn Fn(&str) -> Option<String>,
) -> bool {
    let Some([left, right]) = equality_operands(text) else {
        return false;
    };
    let calls = |operand: &str| calls_owner(operand, owner, free_owner);
    let (actual, expected) = match (calls(&left), calls(&right)) {
        (true, false) => (left, right),
        (false, true) => (right, left),
        _ => return false,
    };
    operand_value(&expected).is_some_and(|value| {
        calls(&value)
            && terms_outside_owner_calls(&actual, owner) == terms_outside_owner_calls(&value, owner)
    })
}

/// A collection getter reads an owner-written binding rather than spelling
/// the mutator in its operand. Keep the existing transitive expected-value
/// veto for this authenticated read too, including immutable expected aliases.
/// This is only a refusal; it supplies neither reach nor observer identity.
fn collection_operand_reaches_owner(
    text: &str,
    owner: &str,
    bound_value: &dyn Fn(&str) -> Option<String>,
    reaches_owner: &dyn Fn(Option<&str>, &str) -> bool,
) -> bool {
    equality_operands(text).is_some_and(|operands| {
        operands.iter().any(|operand| {
            let value = bound_value(operand);
            called_paths(value.as_deref().unwrap_or(operand))
                .iter()
                .any(|(ty, called)| called != owner && reaches_owner(ty.as_deref(), called))
        })
    })
}

/// RIPR-SPEC-0035 self-computed expected value (#5830): an `assert_eq!`
/// with one operand calling `owner` and the other calling a function that
/// transitively reaches `owner`. Both sides then carry the changed
/// behavior, so a wrong owner value moves them together and the equality
/// still holds: `assert_eq!(invoice(3, 100), sub + tax(sub))` for a
/// changed `tax` that `invoice` calls. An operand that computes its
/// value without the owner (a literal, or a call that never reaches it)
/// keeps the assertion's strength.
fn expected_computed_through_owner(
    text: &str,
    owner: &str,
    free_owner: bool,
    reaches_owner: &dyn Fn(Option<&str>, &str) -> bool,
) -> bool {
    let Some([left, right]) = equality_operands(text) else {
        return false;
    };
    let (left, right) = (left.as_str(), right.as_str());
    let reaches = |operand: &str| {
        called_paths(operand)
            .iter()
            .any(|(ty, called)| called != owner && reaches_owner(ty.as_deref(), called))
    };
    match (
        calls_owner(left, owner, free_owner),
        calls_owner(right, owner, free_owner),
    ) {
        // Both sides run the owner. Unless the code around the owner calls
        // differs (`tax(250) * 2` against `tax(250) + 8` pins the owner's
        // value), the sides move together; reordering, parentheses or a
        // path prefix (`2 * tax(250)`, `crate::tax(250)`) do not count as
        // a difference (#6970 review).
        (true, true) => {
            terms_outside_owner_calls(left, owner) == terms_outside_owner_calls(right, owner)
        }
        (true, false) => reaches(right),
        (false, true) => reaches(left),
        _ => false,
    }
}

/// The identifiers and literals of `operand` outside every call of `owner`
/// (its arguments and any `path::` prefix included), sorted, with
/// comments and string contents masked. Operators and grouping are
/// dropped, so equal multisets mean the operands differ at most in order,
/// grouping or what they pass the owner.
fn terms_outside_owner_calls(operand: &str, owner: &str) -> Vec<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(operand);
    let bytes = masked.as_bytes();
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut terms = Vec::new();
    let mut path = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if !is_word(bytes[index]) {
            if !(bytes[index] == b':' && bytes.get(index + 1) == Some(&b':')) {
                terms.append(&mut path);
            }
            index += if bytes[index] == b':' && bytes.get(index + 1) == Some(&b':') {
                2
            } else {
                1
            };
            continue;
        }
        let start = index;
        while index < bytes.len() && is_word(bytes[index]) {
            index += 1;
        }
        let word = &masked[start..index];
        let rest = masked[index..].trim_start();
        if word == owner && rest.starts_with('(') {
            // Drop the path prefix and skip the balanced argument list.
            path.clear();
            let mut depth = 0usize;
            let mut cursor = masked.len() - rest.len();
            while cursor < bytes.len() {
                match bytes[cursor] {
                    b'(' => depth += 1,
                    b')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            cursor += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                cursor += 1;
            }
            index = cursor;
            continue;
        }
        path.push(word.to_string());
    }
    terms.append(&mut path);
    terms.sort();
    terms
}

/// The bare-scrutinee convention of the synthesized guarded-Result-match
/// oracle text (extract::oracles::scan): the scrutinee path is embedded
/// directly after `match `, so a BARE one-segment scrutinee appears as
/// `match <callee>(`. A qualified scrutinee (`match helpers::parse(..)`)
/// never contains that substring — reveal cannot resolve a qualified path
/// to the probe owner's identity, so its confirmation stays unverified
/// (#3731 review; identity resolution tracked on #3727).
fn guarded_oracle_names_bare_callee(text: &str, callee: &str) -> bool {
    text.contains(&format!("match {callee}("))
}

fn producer_owned_result_identity(
    context: &RevealMatchContext,
    assertion: &OracleFact,
    import_defeats_owner: bool,
    cross_package_defeats_owner: bool,
) -> bool {
    context.owner_callee.is_some_and(|owner| {
        matches!(assertion.kind, OracleKind::GuardedResultMatch)
            && matches!(
                context.family,
                ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
            )
            && !import_defeats_owner
            && !cross_package_defeats_owner
            && !context.owner_shadowed
            && guarded_oracle_names_bare_callee(&assertion.text, owner)
            && context
                .error_construction_variant
                .is_none_or(|variant| contains_as_whole_word(&assertion.text, variant))
            && (matches!(context.family, ProbeFamily::ErrorPath)
                || context.error_construction_variant.is_some()
                || assertion.ok_value_observed == Some(true))
    })
}

/// String literals in a match-arm pattern (left of the arm separator `=>`).
/// Empty when the expression has no arm separator: without a statically
/// established pattern there is no literal arm identity to confirm.
///
/// The separator is the first `=>` outside string/character literals and
/// comments (a `=>` inside literal content such as `"sensor=>legacy"` is
/// not an arm separator). Values are decoded literal values, so a raw
/// spelling and a cooked spelling with different decoded values never
/// equate (`r"sensor\n"` is not `"sensor\n"`).
fn match_arm_pattern_literals(expression: &str) -> Vec<String> {
    match find_fat_arrow(expression) {
        Some(separator) => match_arm_string_values(&expression[..separator]),
        None => Vec::new(),
    }
}

/// Whether the parser-owned match-arm pattern includes a guard before `=>`.
///
/// The `if` keyword must sit outside string/character literals and comments,
/// so `"if" =>` and comments do not create a guard. This slice deliberately
/// fails closed for guarded arms: matching the pattern literal alone does
/// not establish guard satisfaction.
fn match_arm_pattern_has_guard(expression: &str) -> bool {
    let Some(separator) = find_fat_arrow(expression) else {
        return false;
    };
    contains_guard_if(&expression[..separator])
}

/// Byte index of the `=` in the first `=>` outside string/character literals
/// and comments. A fat arrow inside literal content or a comment never
/// separates a match arm from its body.
pub(super) fn find_fat_arrow(text: &str) -> Option<usize> {
    let opaque = lex_opaque_ranges(text);
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index + 1 < bytes.len() {
        if opaque
            .iter()
            .any(|(start, end)| index >= *start && index < *end)
        {
            index += 1;
            continue;
        }
        if bytes[index] == b'=' && bytes[index + 1] == b'>' {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// True when a whole-word `if` occurs outside string/character literals and
/// comments. Raw-string contents (including `r#"if"#`) never count.
fn contains_guard_if(pattern: &str) -> bool {
    let opaque = lex_opaque_ranges(pattern);
    let bytes = pattern.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if opaque
            .iter()
            .any(|(start, end)| index >= *start && index < *end)
        {
            index += 1;
            continue;
        }
        let is_if = bytes[index] == b'i'
            && rest_at(pattern, index).starts_with("if")
            && !is_rust_word_continue_at(pattern, index + 2);
        if is_if {
            let before = if index == 0 {
                None
            } else {
                pattern
                    .get(..index)
                    .and_then(|before| before.chars().next_back())
            };
            if before.is_none_or(|ch| !is_rust_word_char(ch)) {
                return true;
            }
        }
        index += 1;
    }
    false
}

/// Suffix of `text` at byte `index`, or empty when `index` is past the end
/// or inside a multibyte character. Structural scans use this so
/// non-ASCII literal contents can never panic byte slicing.
fn rest_at(text: &str, index: usize) -> &str {
    text.get(index..).unwrap_or("")
}

fn is_rust_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_rust_word_continue_at(text: &str, index: usize) -> bool {
    text.get(index..)
        .is_some_and(|rest| rest.chars().next().is_some_and(is_rust_word_char))
}

/// Byte ranges (prefix and quotes included) of the string-literal spans in
/// `text`, covering cooked (`"..."`, `b"..."`) and raw (`r"..."`,
/// `r#"..."#`, `br...`) spellings. Comments and character literals never
/// produce spans.
pub(super) fn string_span_ranges(text: &str) -> Vec<(usize, usize)> {
    lex_strings(text)
        .into_iter()
        .map(|(start, end, _)| (start, end))
        .collect()
}

/// True when `text` holds a string literal that never terminates. The lexer
/// extends such a span to the end of the text, so structural scans fail
/// closed instead of reading past it.
fn has_unterminated_string(text: &str) -> bool {
    // Only an unterminated literal reaches the end of the text without a
    // decoded value; an invalid escape keeps its closing quote and span.
    lex_strings(text)
        .into_iter()
        .any(|(_, end, value)| value.is_none() && end == text.len() && !text.is_empty())
}

/// Decoded string-literal values in `text`, sorted and deduplicated.
/// A raw spelling contributes its verbatim content while a cooked spelling
/// contributes its unescaped value, so spellings with different decoded
/// values never equate. An undecodable or unterminated literal contributes
/// nothing (fail closed).
fn match_arm_string_values(text: &str) -> Vec<String> {
    let mut values = lex_strings(text)
        .into_iter()
        .filter_map(|(_, _, value)| value)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    values.sort();
    values.dedup();
    values
}

/// Byte ranges of every lexically opaque region in `text`: string literals
/// (cooked and raw), character literals, line comments, and (nesting-aware)
/// block comments. Structural scans skip these ranges so literal contents
/// never read as syntax.
fn lex_opaque_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut opaque = Vec::new();
    for (start, end, _) in lex_strings(text) {
        opaque.push((start, end));
    }
    let mut index = 0usize;
    let bytes = text.as_bytes();
    while index < bytes.len() {
        if opaque
            .iter()
            .any(|(start, end)| index >= *start && index < *end)
        {
            index += 1;
            continue;
        }
        let rest = rest_at(text, index);
        if rest.starts_with("//") {
            let end = rest.find('\n').map_or(text.len(), |offset| index + offset);
            opaque.push((index, end));
            index = end;
            continue;
        }
        if rest.starts_with("/*") {
            let end = block_comment_end(text, index);
            opaque.push((index, end));
            index = end;
            continue;
        }
        if rest.starts_with('\'')
            && let Some(end) = char_literal_end(text, index)
        {
            opaque.push((index, end));
            index = end;
            continue;
        }
        index += 1;
    }
    opaque
}

/// End byte index of the nesting-aware block comment opening at `start`.
/// An unterminated comment extends to the end of the text so structural
/// scans fail closed instead of reading past it.
fn block_comment_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut cursor = start;
    while cursor < bytes.len() {
        if rest_at(text, cursor).starts_with("/*") {
            depth += 1;
            cursor += 2;
        } else if rest_at(text, cursor).starts_with("*/") {
            depth -= 1;
            cursor += 2;
            if depth == 0 {
                break;
            }
        } else {
            cursor += 1;
        }
    }
    cursor
}

/// String literals as `(span_start, span_end, decoded_value)`. Cooked
/// literals decode standard escapes; raw literals contribute verbatim
/// content. Line and (nesting-aware) block comments are skipped, so quoted
/// comment text never contributes a value while genuine strings containing
/// comment delimiters still lex as strings. An undecodable literal keeps
/// its span with no value, and an unterminated literal extends to the end
/// of the text with no value, so downstream structural scans fail closed
/// instead of reading past it.
pub(super) fn lex_strings(text: &str) -> Vec<(usize, usize, Option<String>)> {
    let mut literals = Vec::new();
    let mut index = 0usize;
    let bytes = text.as_bytes();
    while index < bytes.len() {
        let rest = rest_at(text, index);
        if rest.starts_with("//") {
            index = rest.find('\n').map_or(text.len(), |offset| index + offset);
            continue;
        }
        if rest.starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if let Some((end, value)) = raw_string_at(text, index) {
            literals.push((index, end, Some(value)));
            index = end;
            continue;
        }
        if rest.starts_with('\'')
            && let Some(end) = char_literal_end(text, index)
        {
            index = end;
            continue;
        }
        let cooked_start = if rest.starts_with('"') || rest.starts_with("b\"") {
            Some(index)
        } else {
            None
        };
        if let Some(start) = cooked_start {
            let quote = start + usize::from(text[start..].starts_with('b'));
            match cooked_string_at(text, quote) {
                Some((end, value)) => {
                    literals.push((start, end, value));
                    index = end;
                }
                None => {
                    literals.push((start, text.len(), None));
                    break;
                }
            }
            continue;
        }
        index += 1;
    }
    literals
}

/// Raw string at `start` (`r"..."`, `r#"..."#`, `br...`), returning the end
/// byte index and the verbatim content. `None` when no raw string opens
/// here or the terminator is missing (the caller then advances one byte).
fn raw_string_at(text: &str, start: usize) -> Option<(usize, String)> {
    let mut cursor = start;
    if rest_at(text, cursor).starts_with('b') {
        cursor += 1;
    }
    if !rest_at(text, cursor).starts_with('r') {
        return None;
    }
    cursor += 1;
    let mut hashes = 0usize;
    while rest_at(text, cursor).starts_with('#') {
        hashes += 1;
        cursor += 1;
    }
    if !rest_at(text, cursor).starts_with('"') {
        return None;
    }
    cursor += 1;
    let content_start = cursor;
    let bytes = text.as_bytes();
    while cursor < bytes.len() {
        if bytes[cursor] == b'"' {
            let mut tail = cursor + 1;
            let mut seen = 0usize;
            while seen < hashes && tail < bytes.len() && bytes[tail] == b'#' {
                seen += 1;
                tail += 1;
            }
            if seen == hashes {
                return Some((tail, text[content_start..cursor].to_string()));
            }
        }
        cursor += 1;
    }
    None
}

/// Cooked string starting at the opening `"` byte index `quote`, returning
/// the end byte index and the decoded value (`None` value on an invalid
/// escape). `None` when the string never terminates.
fn cooked_string_at(text: &str, quote: usize) -> Option<(usize, Option<String>)> {
    let mut value = String::new();
    let mut valid = true;
    let mut index = quote + 1;
    let bytes = text.as_bytes();
    while index < bytes.len() {
        let ch = rest_at(text, index).chars().next()?;
        if ch == '"' {
            return Some((index + 1, valid.then(|| value.clone())));
        }
        if ch != '\\' {
            value.push(ch);
            index += ch.len_utf8();
            continue;
        }
        match decode_cooked_escape(text, index) {
            Some((consumed, decoded)) => {
                value.push_str(&decoded);
                index += consumed;
            }
            None => {
                valid = false;
                index += 1;
            }
        }
    }
    None
}

/// Decode one cooked escape at the `\` byte index `start`, returning the
/// consumed byte count and the decoded text. Covers `\\`, `\"`, `\'`,
/// `\n`, `\r`, `\t`, `\0`, `\xNN`, `\u{...}`, and the
/// backslash-newline line continuation.
fn decode_cooked_escape(text: &str, start: usize) -> Option<(usize, String)> {
    let rest = &text[start..];
    let mut chars = rest.chars();
    if chars.next() != Some('\\') {
        return None;
    }
    match chars.next()? {
        '\\' => Some((2, "\\".to_string())),
        '"' => Some((2, "\"".to_string())),
        '\'' => Some((2, "'".to_string())),
        'n' => Some((2, "\n".to_string())),
        'r' => Some((2, "\r".to_string())),
        't' => Some((2, "\t".to_string())),
        '0' => Some((2, "\0".to_string())),
        'x' => {
            let digits = rest.get(2..4)?;
            let byte = u8::from_str_radix(digits, 16).ok()?;
            Some((4, (byte as char).to_string()))
        }
        'u' => {
            let braced = rest.strip_prefix("\\u{")?;
            let end = braced.find('}')?;
            let scalar = u32::from_str_radix(&braced[..end], 16).ok()?;
            let decoded = char::from_u32(scalar)?;
            Some((3 + end + 1, decoded.to_string()))
        }
        '\n' => {
            let mut consumed = 2usize;
            for ch in rest[2..].chars() {
                if ch.is_whitespace() {
                    consumed += ch.len_utf8();
                } else {
                    break;
                }
            }
            Some((consumed, String::new()))
        }
        _ => None,
    }
}

/// End byte index of the character literal opening at `start`, or `None`
/// when the `'` begins a lifetime rather than a character literal.
fn char_literal_end(text: &str, start: usize) -> Option<usize> {
    let rest = &text[start + 1..];
    let mut chars = rest.char_indices().peekable();
    let (_, first) = chars.next()?;
    if first == '\n' {
        return None;
    }
    if first == '\\' {
        let mut cursor = 1usize;
        let mut found = false;
        for (offset, ch) in chars {
            cursor = offset + ch.len_utf8();
            if ch == '\'' {
                found = true;
                break;
            }
            if ch == '\n' || cursor > 10 {
                return None;
            }
        }
        if !found {
            return None;
        }
        return Some(start + 1 + cursor);
    }
    let (offset, _) = chars.next()?;
    if rest[offset..].starts_with('\'') {
        return Some(start + 1 + offset + 1);
    }
    None
}

/// Direct string-literal inputs supplied by the observed owner call.
///
/// Match-arm confirmation is intentionally narrower than arbitrary literal
/// occurrence. Only the two compared operands of `assert_eq!` / `assert_ne!`
/// are observed. Diagnostic arguments are ignored. Within a compared operand,
/// the complete expression must be a syntactically bare owner call with one
/// direct string-literal argument. Qualified paths, methods, wrappers,
/// conditionals, blocks, variables, and transformed/nested inputs fail closed.
pub(super) fn split_top_level_arguments(text: &str) -> Option<Vec<&str>> {
    let opaque = lex_opaque_ranges(text);
    let mut arguments = Vec::new();
    let mut start = 0usize;
    let mut stack = Vec::new();

    for (index, ch) in text.char_indices() {
        if opaque
            .iter()
            .any(|(range_start, range_end)| index >= *range_start && index < *range_end)
        {
            continue;
        }

        match ch {
            '(' | '[' | '{' => stack.push(ch),
            ')' if stack.pop() != Some('(') => return None,
            ']' if stack.pop() != Some('[') => return None,
            '}' if stack.pop() != Some('{') => return None,
            ',' if stack.is_empty() => {
                arguments.push(text[start..index].trim());
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }

    if !stack.is_empty() {
        return None;
    }
    if has_unterminated_string(text) {
        return None;
    }
    arguments.push(text[start..].trim());
    Some(arguments)
}

pub(super) fn matching_parenthesis(text: &str, opening: usize) -> Option<usize> {
    let opaque = lex_opaque_ranges(text);
    let mut depth = 0usize;

    for (relative, ch) in text[opening..].char_indices() {
        let index = opening + relative;
        if opaque
            .iter()
            .any(|(range_start, range_end)| index >= *range_start && index < *range_end)
        {
            continue;
        }

        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

pub(in crate::analysis) fn assertion_comparison_operands(text: &str) -> Option<[&str; 2]> {
    let spans = string_span_ranges(text);
    for macro_name in ["assert_eq!", "assert_ne!"] {
        let mut search_from = 0usize;
        while let Some(relative) = text[search_from..].find(macro_name) {
            let start = search_from + relative;
            if spans
                .iter()
                .any(|(span_start, span_end)| start >= *span_start && start < *span_end)
            {
                search_from = start + macro_name.len();
                continue;
            }

            let mut opening = start + macro_name.len();
            while text[opening..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
            {
                opening += text[opening..].chars().next()?.len_utf8();
            }
            if text[opening..].chars().next()? != '(' {
                search_from = start + macro_name.len();
                continue;
            }
            let closing = matching_parenthesis(text, opening)?;
            let arguments = split_top_level_arguments(&text[opening + 1..closing])?;
            if arguments.len() < 2 {
                return None;
            }
            return Some([arguments[0], arguments[1]]);
        }
    }
    None
}

fn direct_owner_string_input(expression: &str, owner: &str) -> Option<String> {
    let expression = expression.trim();
    let rest = expression.strip_prefix(owner)?;
    if rest
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return None;
    }

    let rest = rest.trim_start();
    if !rest.starts_with('(') {
        return None;
    }
    let opening = expression.len() - rest.len();
    let closing = matching_parenthesis(expression, opening)?;
    if !expression[closing + 1..].trim().is_empty() {
        return None;
    }

    let arguments = split_top_level_arguments(&expression[opening + 1..closing])?;
    if arguments.len() != 1 {
        return None;
    }
    let argument = arguments[0].trim();
    let spans = string_span_ranges(argument);
    if spans.len() != 1 || spans[0] != (0, argument.len()) {
        return None;
    }
    let mut literals = match_arm_string_values(argument);
    (literals.len() == 1).then(|| literals.remove(0))
}

fn owner_call_literals(text: &str, owner: &str) -> Vec<String> {
    let Some(operands) = assertion_comparison_operands(text) else {
        return Vec::new();
    };
    let mut literals = operands
        .into_iter()
        .filter_map(|operand| direct_owner_string_input(operand, owner))
        .collect::<Vec<_>>();
    literals.sort();
    literals.dedup();
    literals
}

/// Returns `(matched, has_token_match)`.
///
/// `matched` is true when the assertion should be associated with this probe
/// (via token text, family kind, or single-assertion escape hatch).
/// `has_token_match` is true when the assertion text contains an identifier
/// token from the probe expression that is specific enough to confirm this
/// particular sub-expression is being observed.
///
/// For `MatchArm` probes, `has_token_match` uses only the **variant** tokens
/// (`match_arm_variants`, the identifiers immediately after `::` in the probe
/// expression). This prevents a sibling-arm assertion like `Mode::Warm` from
/// clearing `observation_unverified` for a probe on `Mode::Frozen`, because
/// the shared qualifier token `Mode` is excluded from the confirmation set.
/// When the expression contains no `::` (e.g. `None => 0,`), the variant
/// token list is empty and variant matching contributes nothing. String
/// literals in the arm PATTERN additionally confirm, but only when supplied
/// as inputs to the changed owner (`route("sensor")`): result-side literals
/// never confirm (a sibling returning the same literal does not select this
/// arm), and diagnostic/message literals never confirm. The owner's bare
/// callee name scopes the match; without a known owner nothing confirms.
///
/// For probes whose changed expression constructs an exact error variant,
/// with `ExactErrorVariant` assertions (RIPR-SPEC-0106, Part B): when
/// `error_construction_variant` is `Some`, the oracle is gated on the changed
/// expression's specific variant token:
/// - `ErrorPath` probes: the assertion must pin that variant to match at all.
///   A sibling-variant assertion (`CalcError::Negative`) does not associate
///   with a `CalcError::TooLarge` probe — both share the `CalcError`
///   qualifier token, but only the variant token (`TooLarge`) is specific.
/// - Other direct families (e.g. a `return_value` or `field_construction`
///   probe on an `Err(...)` construction): the assertion stays associated
///   through the standard match rules, but only a variant-pinned text sets
///   `has_token_match`, so a sibling-variant oracle leaves observation
///   unverified instead of crediting discrimination for an unrelated seam.
///
/// Without `error_construction_variant` (probe has no parseable variant),
/// falls back to the standard `token_match` behavior — except for #3700
/// wrapper error seams (`context.wrapper_seam` is `true`), where lexical
/// matching can never confirm observation: the variant binding of a
/// `map_err` conversion is not statically establishable, so the seam stays
/// below `exposed` and carries the typed
/// `wrapper_error_binding_unresolved` limitation.
///
/// A `GuardedResultMatch` assertion confirms a probe only through the
/// producer-owned binding, under five #3731 fail-closed gates: the
/// synthesized text must embed a BARE one-segment scrutinee
/// (`match <owner>(..)` — a qualified path's identity is unresolvable
/// here, #3727), when the changed expression constructs an exact
/// error variant the guarded pin must name that exact variant, the
/// related test's file must not import the owner callee's bare name from
/// a FOREIGN path (a same-name import makes the bare binding ambiguous —
/// see `use_statements_import_foreign_callee_name`), the test's own package
/// must not define a same-named function while the changed owner lives in
/// another package (a bare call may bind the test package's own function —
/// the cross-package ambiguity gate), and — for a return-value probe whose
/// changed value is the SUCCESS payload — the match's Ok arm must observe
/// the unwrapped value (RIPR-SPEC-0175; the fact's extraction-time
/// `ok_value_observed` decision): a routing form with no Ok arm and a
/// payload-ignoring `Ok(_) => ..` arm never observe a changed Ok value, so
/// those confirmations are refused (fail closed, under-credit). For a
/// variant-carrying probe
/// the qualifier token is not a specificity signal, so the guarded
/// oracle's `has_token_match` is exactly the variant-gated owner binding.
fn assertion_matches_probe_detail_with_literals(
    context: &RevealMatchContext,
    assertion: &OracleFact,
    assertion_count: usize,
    import_defeats_owner: bool,
    cross_package_defeats_owner: bool,
    owner_pinned: bool,
    owner_bound: bool,
) -> (bool, bool) {
    let RevealMatchContext {
        probe_tokens,
        confirmation_tokens,
        effect_literals,
        match_arm_variants,
        match_arm_literals,
        match_arm_guarded,
        error_construction_variant,
        error_construction_qualifier,
        family,
        wrapper_seam,
        owner_callee,
        arm_selector,
        arm_inputs_readable,
        arm_pattern_pinned,
        arm_lent_selected,
        arm_result_remapped,
        owner_scoped_tokens,
        owner_shadowed,
        sibling_excluded,
        owner_pin_required,
        removed_variant_arm: _,
        removed_variant_selected,
    } = *context;
    // #4748: use the same operand boundary as extraction, including token and
    // exact-variant matching. A genuine error oracle cannot borrow its changed
    // reader/variant identity from a diagnostic argument either. Preserve the
    // original OracleFact for public rendering and producer-owned guarded facts.
    let scoped_assertion = (matches!(family, ProbeFamily::ErrorPath)
        && !matches!(assertion.kind, OracleKind::GuardedResultMatch))
    .then(|| crate::analysis::extract::assertion_oracle_text(&assertion.text))
    .flatten()
    .map(|text| OracleFact {
        text,
        ..assertion.clone()
    });
    let assertion = scoped_assertion.as_ref().unwrap_or(assertion);
    let token_match = probe_tokens
        .iter()
        .any(|token| contains_as_whole_word(&assertion.text, token));
    // #5830: the subset of `token_match` that can confirm observation. An
    // owner-scoped token counts only when the assertion is bound to the
    // owner's result: it calls the owner, or names a test `let` bound from
    // an owner call (`let value = score(1); assert!(matches!(value, 2))`).
    // Scope this lexical token confirmation to return assertion operands,
    // not diagnostics. Keep full text for association and rendering.
    let top_level_assertion = [
        "assert!(",
        "assert_eq!(",
        "assert_ne!(",
        "debug_assert!(",
        "debug_assert_eq!(",
        "debug_assert_ne!(",
        "assert_matches!(",
        "debug_assert_matches!(",
        "ensure!(",
    ]
    .iter()
    .any(|prefix| assertion.text.trim_start().starts_with(prefix));
    let return_operands = (matches!(family, ProbeFamily::ReturnValue) && top_level_assertion)
        .then(|| crate::analysis::extract::assertion_oracle_text(&assertion.text))
        .flatten();
    let confirmation_text = return_operands.as_deref().unwrap_or(&assertion.text);
    let confirming_token_match = confirmation_tokens
        .unwrap_or(probe_tokens)
        .iter()
        .any(|token| {
            probe_tokens.contains(token)
                && contains_as_whole_word(confirmation_text, token)
                && (owner_bound || !owner_scoped_tokens.contains(token))
        });
    let effect_literal_match = !effect_literals.is_empty()
        && rust_string_literals(&assertion.text)
            .iter()
            .any(|literal| effect_literals.contains(literal));
    // #3709: a guarded Result match whose scrutinee directly calls the
    // probe's owner observes the owner's returned `Result` — the sink every
    // value/error behavior in the owner flows through — regardless of the
    // changed line's tokens. The oracle's text embeds the scrutinee callee,
    // so the binding is same-entity by name, not token coincidence; a
    // shadowed callee never produces the oracle (extraction-side defeat),
    // and only the result-defined families (ErrorPath, ReturnValue) credit:
    // a changed effect or call inside the owner need not flow through the
    // matched result, so those families keep their existing observers.
    //
    // #3731 review, four fail-closed gates on the owner shortcut:
    // - BARE scrutinee only. The synthesized text embeds the scrutinee path
    //   after `match `, so a one-segment scrutinee reads `match <callee>(`;
    //   a qualified path (`match helpers::parse(..)`) names an entity this
    //   lexical view cannot resolve to the probe owner (an imported or
    //   re-exported same-named callee is exactly the token-coincidence
    //   family), so its observation stays unverified. Qualified-path
    //   identity resolution is the #3727 follow-up.
    // - Exact variant when the changed expression constructs one. A probe
    //   with an `error_construction_variant` is confirmed only when the
    //   guarded oracle's pin names that exact variant; a sibling-variant
    //   (or type-only) guard does not observe the changed error
    //   (RIPR-SPEC-0106 Part B, mirrored from the ExactErrorVariant gate).
    // - No foreign same-name import in the related test's file (F11). An
    //   import of the callee's bare name from a path outside the analyzed
    //   crate makes the bare binding ambiguous between the owner and the
    //   imported callee, so the confirmation is refused (fail-closed
    //   under-credit). An own-crate import (`use this_crate::callee;` — the
    //   normal integration-test binding) is the owner's own export and does
    //   not defeat.
    // - No same-named function in the test's OWN package when the owner
    //   lives in another package (G1). The RustIndex knows the test
    //   package's own functions; a bare `match <callee>(..)` scrutinee in
    //   that test may bind the local definition instead of the owner, so
    //   the confirmation is refused (fail-closed under-credit).
    // - Ok-arm observation for success-payload return-value probes
    //   (RIPR-SPEC-0175). A return-value probe whose changed expression
    //   does NOT construct an exact error variant is a probe on the
    //   owner's returned success value: it is discriminated only when the
    //   match's Ok arm observes the unwrapped value. The routing form (no
    //   Ok arm — the success value flows into a trivial catch-all) and a
    //   payload-ignoring `Ok(_) => ..` arm never observe a changed Ok
    //   value, so the confirmation is refused (fail closed, under-credit;
    //   the extraction-time `ok_value_observed` decision rides the fact).
    //   A return-value probe on an exact Err construction keeps the
    //   Err-guard discriminator — the pin gate above names the changed
    //   variant — the same principle that leaves ErrorPath probes
    //   unchanged here.
    let producer_owned_result = producer_owned_result_identity(
        context,
        assertion,
        import_defeats_owner,
        cross_package_defeats_owner,
    );
    // #4478: an `assert_eq!` whose operand is a call naming the owner pins
    // the owner's whole return value, which a changed `return_value`
    // expression flows into when the owner's return paths make it the
    // value's source (`owner_pin` decides that and the call's identity).
    // Same defeats as the guarded-match shortcut above: no foreign
    // same-name import, no same-named function in the test's own package,
    // and the exact variant when the changed expression constructs one.
    let owner_return_pinned = owner_return_pin_holds(
        context,
        assertion,
        owner_pinned,
        import_defeats_owner,
        cross_package_defeats_owner,
    );
    // #7063: on a construction whose change may sit only in its payload,
    // only the owner-return pin confirms observation: a whole-value equality
    // tied to the owner call. A variant token, a `matches!` or guarded match
    // on the variant, a written-out equality not tied to the owner, or a
    // shared field name says nothing about the payload's value (fail closed).
    let required_pin_observed = !owner_pin_required || owner_return_pinned;
    // For MatchArm probes, restrict the confirmation check to variant-only
    // tokens (post-`::`). The qualifier ("Mode" in "Mode::Frozen") is shared
    // across all arms and therefore cannot confirm this specific arm.
    // For #3700 wrapper error seams there is no confirmation signal at all:
    // every lexical overlap between the seam expression and a witness text
    // (parameter names, the callee name, `Into::into`, a message string) is
    // token coincidence by construction, so observation stays unverified and
    // the seam cannot read `exposed` from lexical heuristics.
    let has_token_match = if arm_result_remapped && matches!(family, ProbeFamily::MatchArm) {
        // #12143: a consumer of the match value (`.map_err(..)`, a `let`
        // read later) can make the changed and original arm results equal, so
        // neither a selection nor a variant token observes this arm.
        false
    } else if arm_lent_selected && matches!(family, ProbeFamily::MatchArm) {
        // RIPR-SPEC-0229 decisions 5 and 7: the owner call receives a lent
        // input (a helper's literal or a table row's cell) that selects the
        // arm, under the same owner defeats. A test that names the owner
        // (every table test) must also read as the direct path requires:
        // each mention a readable call, no owner result bound with `let`
        // that may stand on the expected side, and no local shadow.
        !import_defeats_owner
            && !cross_package_defeats_owner
            && !owner_shadowed
            && (arm_selector.is_none() || arm_inputs_readable)
    } else if let Some(selector) = arm_selector
        && matches!(family, ProbeFamily::MatchArm)
    {
        // RIPR-SPEC-0229 selection outranks tokens: once the arm's
        // scrutinee is a direct owner input, a variant token or argument
        // literal anywhere in the assertion confirms nothing; only a
        // readable owner call whose input selects the arm does. Same owner
        // ambiguity defeats as the literal rule below.
        arm_inputs_readable
            && !import_defeats_owner
            && !cross_package_defeats_owner
            && (selector.assertion_selects(&assertion.text) || arm_pattern_pinned)
    } else if matches!(family, ProbeFamily::MatchArm) {
        !match_arm_guarded
            && (match_arm_variants
                .iter()
                .any(|v| contains_as_whole_word(&assertion.text, v))
                || !match_arm_literals.is_empty()
                    && !import_defeats_owner
                    && !cross_package_defeats_owner
                    && owner_callee.is_some_and(|owner| {
                        owner_call_literals(&assertion.text, owner)
                            .iter()
                            .any(|literal| match_arm_literals.contains(literal))
                    }))
    } else if wrapper_seam {
        // A #3700 wrapper error seam stays unconfirmable: see above.
        false
    } else if matches!(family, ProbeFamily::ErrorPath) && !assertion_observes_error(assertion) {
        // A changed error path (`reader.read(buf)?`, `return Err(..)`) is
        // visible to a test only as an error. An assertion that never
        // touches an error (`assert_eq!(reader.len(), 10)`) cannot observe
        // it, however many identifiers it shares with the changed line.
        false
    } else if !required_pin_observed {
        false
    } else if matches!(assertion.kind, OracleKind::GuardedResultMatch)
        && error_construction_variant.is_some()
    {
        // Mirror of the ExactErrorVariant gate (#3731 review): for a
        // variant-carrying probe, a guarded Result match confirms only
        // through the variant-gated owner binding above. The shared
        // enum-qualifier token (`ParseError` in `Err(ParseError::..)`) is
        // not a specificity signal — a guard pinning a sibling variant of
        // the same error type would otherwise clear the unverified flag.
        producer_owned_result
    } else {
        confirming_token_match
            || effect_literal_match
            || producer_owned_result
            || owner_return_pinned
    };
    // PR #6786 review: an assertion of any other kind (an `exact_value`
    // `assert!(matches!(e, PayError::Limit))` inside a match arm) that names
    // the changed error's enum only through sibling variants shares just
    // the enum qualifier with the changed line. Same outcome as the
    // ExactErrorVariant gate below with a non-matching variant: an
    // ErrorPath probe does not match it at all, and no family confirms
    // observation through it. Guarded matches keep their own variant gate
    // (`producer_owned_result`) above.
    if !matches!(
        assertion.kind,
        OracleKind::ExactErrorVariant | OracleKind::GuardedResultMatch
    ) && let (Some(variant), Some(qualifier)) =
        (error_construction_variant, error_construction_qualifier)
        && names_only_sibling_variants(&assertion.text, qualifier, variant)
    {
        if sibling_excluded {
            // #7063 rule 7: excluding a sibling says nothing about the
            // changed variant's payload.
            return (true, required_pin_observed);
        }
        if matches!(family, ProbeFamily::ErrorPath) {
            return (false, false);
        }
        return (token_match || effect_literal_match, false);
    }
    // Fail-closed: if error_construction_variant is None (no parseable variant
    // in the probe), fall through to the standard token_match + family_match
    // check below.
    if matches!(assertion.kind, OracleKind::ExactErrorVariant)
        && let Some(variant) = error_construction_variant
    {
        // #12110: the pin of the variant the change removed, on an owner
        // call selecting the changed arm, fails once the arm yields the new
        // variant. It confirms only where a payload-free change needs no
        // owner-return pin (`required_pin_observed`).
        let variant_matches =
            contains_as_whole_word(&assertion.text, variant) || removed_variant_selected;
        let variant_confirms = variant_matches && required_pin_observed;
        if matches!(family, ProbeFamily::ErrorPath) {
            return (variant_matches, variant_confirms);
        }
        return (token_match || effect_literal_match, variant_confirms);
    }
    let family_match = oracle_matches_family(family, assertion);
    let matched = token_match
        || effect_literal_match
        || family_match
        || producer_owned_result
        || owner_return_pinned
        || assertion_count == 1;
    (matched, has_token_match)
}

/// #4478: whether an owner-pinned assertion keeps its pin after the
/// reveal-side defeats: no foreign same-name import, no same-named
/// function in the test's own package, and the exact variant when the
/// changed expression constructs one. The one authority for both the
/// match decision and the credited owner-pin outcome (#6692).
fn owner_return_pin_holds(
    context: &RevealMatchContext,
    assertion: &OracleFact,
    owner_pinned: bool,
    import_defeats_owner: bool,
    cross_package_defeats_owner: bool,
) -> bool {
    owner_pinned
        && !import_defeats_owner
        && !cross_package_defeats_owner
        && context
            .error_construction_variant
            .is_none_or(|variant| contains_as_whole_word(&assertion.text, variant))
}

#[cfg(test)]
#[allow(
    clippy::too_many_arguments,
    reason = "test-only mirror of the grouped RevealMatchContext inputs"
)]
fn assertion_matches_probe_detail(
    probe_tokens: &[String],
    match_arm_variants: &[String],
    match_arm_literals: &[String],
    error_construction_variant: Option<&str>,
    family: &ProbeFamily,
    assertion: &OracleFact,
    assertion_count: usize,
    owner_callee: Option<&str>,
) -> (bool, bool) {
    assertion_matches_probe_detail_with_literals(
        &RevealMatchContext {
            probe_tokens,
            confirmation_tokens: None,
            effect_literals: &[],
            match_arm_variants,
            match_arm_literals,
            match_arm_guarded: false,
            error_construction_variant,
            error_construction_qualifier: None,
            family,
            wrapper_seam: false,
            owner_callee,
            arm_selector: None,
            arm_inputs_readable: false,
            arm_pattern_pinned: false,
            arm_lent_selected: false,
            arm_result_remapped: false,
            owner_scoped_tokens: &[],
            owner_shadowed: false,
            sibling_excluded: false,
            owner_pin_required: false,
            removed_variant_arm: None,
            removed_variant_selected: false,
        },
        assertion,
        assertion_count,
        false,
        false,
        false,
        false,
    )
}

/// Every `use` declaration of a file source, masked, trimmed, and without
/// its terminating `;` — the callee-independent half of
/// `use_statements_import_foreign_callee_name`, so one scan of a file serves every
/// callee and every probe (see `FileUseStatements`).
pub(in crate::analysis::classify) fn file_use_statements(source: &str) -> Vec<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    all_use_statements(&masked)
        .iter()
        .map(|statement| {
            let statement = statement.trim();
            statement
                .strip_suffix(';')
                .unwrap_or(statement)
                .trim_end()
                .to_string()
        })
        .collect()
}

/// One imported item of a `use` declaration: its full path with
/// whitespace removed (`a::b::C`, `a::E::*`) and the `as` rename, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UsePath {
    pub(super) path: String,
    pub(super) alias: Option<String>,
}

/// Every `use` declaration of `source` flattened into one path per item,
/// with brace lists expanded (`use a::{b, c::*};` -> `a::b`, `a::c::*`).
pub(super) fn flattened_use_paths(source: &str) -> Vec<UsePath> {
    let mut out = Vec::new();
    for statement in file_use_statements(source) {
        if let Some(rest) = statement.trim_start().strip_prefix("use") {
            flatten_use_items("", rest, &mut out);
        }
    }
    out
}

/// [`flattened_use_paths`] restricted to `pub use` declarations, the ones that
/// re-export an item under the declaring module's path (#14407).
pub(super) fn flattened_pub_use_paths(source: &str) -> Vec<UsePath> {
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    for (at, _) in masked.match_indices("pub") {
        if at > 0 && is_ident_byte(bytes[at - 1]) {
            continue;
        }
        let Some(rest) = masked[at + "pub".len()..]
            .strip_prefix(char::is_whitespace)
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix("use"))
            .filter(|rest| rest.starts_with(char::is_whitespace))
        else {
            continue;
        };
        if let Some(stop) = rest.find(';') {
            flatten_use_items("", &rest[..stop], &mut out);
        }
    }
    out
}

fn flatten_use_items(prefix: &str, items: &str, out: &mut Vec<UsePath>) {
    for item in split_top_level_commas(items) {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        match item.find('{') {
            None => {
                let words = item.split_whitespace().collect::<Vec<_>>();
                let (path, alias) = match words.iter().position(|word| *word == "as") {
                    Some(at) => (
                        words[..at].concat(),
                        words.get(at + 1).map(|w| w.to_string()),
                    ),
                    None => (words.concat(), None),
                };
                out.push(UsePath {
                    path: format!("{prefix}{path}"),
                    alias,
                });
            }
            Some(open) => {
                if let Some(close) = matching_brace_close(item, open) {
                    let head = item[..open].split_whitespace().collect::<String>();
                    flatten_use_items(&format!("{prefix}{head}"), &item[open + 1..close], out);
                }
            }
        }
    }
}

/// #3731 review (F11, F22): whether the related test's file imports the
/// owner callee's bare name FROM A FOREIGN PATH — a `use` binding whose
/// first path segment is neither `crate`/`self`/`super` nor one of the
/// analyzed workspace's own package names (`crate_names`). Such an import
/// makes a bare `match <callee>(..)` scrutinee ambiguous between the
/// changed owner and the imported same-named callee, so the reveal-side
/// owner binding must not confirm (fail closed, under-credit). An
/// own-crate import (`use this_crate::callee;` — the normal
/// integration-test binding of the changed owner) binds the owner itself
/// and does not defeat.
///
/// Bounded lexical scan over the masked file source covering ALL `use`
/// declarations (#3731 review F22): file-level items, module-nested `use`s
/// (`mod tests { use other::expect_response; .. }` — the historical
/// harness shape), and function-local imports. A binding is the terminal
/// `::` segment of an import item — a simple path or a (nested) brace-list
/// item; a `callee as alias` rename binds the alias, not the name. Glob
/// (`use p::*;`) imports prove nothing and are not detected, and a
/// brace-rooted `use {..};` with no path prefix counts as foreign (its
/// binding target is not statically the owner's own export) — bounded-scan
/// residuals; parser-backed import resolution is #3727. Scanning past
/// module boundaries can defeat a confirmation for a test the nested
/// import is not visible to — a documented under-credit residual, since
/// lexical scope resolution is exactly what this scan cannot do.
///
/// This is the callee-dependent half; `file_use_statements` produces its
/// statements and `FileUseStatements` memoizes them per file.
fn use_statements_import_foreign_callee_name(
    statements: &[String],
    callee: &str,
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    if callee.is_empty() {
        return false;
    }
    for statement in statements {
        let statement = statement.as_str();
        let Some(first_segment) = use_statement_first_segment(statement) else {
            continue;
        };
        // Both sides compare in crate-identifier form (#3731 review F23):
        // a hyphenated package name (`foo-bar`) is imported through its
        // underscore identifier (`foo_bar`), so every stored crate name
        // admits both spellings.
        let own = crate_names
            .iter()
            .any(|name| name == first_segment || crate_identifier(name) == first_segment);
        let foreign =
            first_segment != "crate" && first_segment != "self" && first_segment != "super" && !own;
        if foreign && use_statement_binds_name(statement, callee) {
            return true;
        }
    }
    false
}

/// Scans `source` and applies the gate in one call. The per-probe defeat
/// reads the same two halves through `FileUseStatements`; the owner-return
/// pin (#4478) calls this directly for a receiver type or trait name.
pub(in crate::analysis) fn file_imports_foreign_callee_name(
    source: &str,
    callee: &str,
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    use_statements_import_foreign_callee_name(&file_use_statements(source), callee, crate_names)
        // #7985: a macro that may define an item of the name rebinds it as
        // an import does, for every direct caller of this shared gate.
        || super::macro_item_names::macro_may_define_item_named(source, callee)
}

/// The crate-identifier form of a manifest name: hyphens normalize to
/// underscores in crate identifiers, so a package named `foo-bar` is
/// imported as `foo_bar` and an import gate must treat the two spellings
/// as the same crate (#3731 review F23).
fn crate_identifier(name: &str) -> String {
    name.replace('-', "_")
}

/// Per-file `use` declarations for the reveal-side same-name-import gate,
/// scanned at most once per file for as long as the memo lives.
///
/// The gate depends only on the test file's source, the owner callee, and
/// the index's package names, never on the probe, so a classification run
/// shares one memo across all its probes (it rides the run-scoped
/// `RelatedTestCandidateIndex`). Re-masking every related test file for
/// every probe was about a third of the sampled stacks of a warm
/// `ripr check` on this repository. The memo must not outlive the index it was filled from.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct FileUseStatements {
    by_file: crate::analysis::sync_memo::SyncMemo<
        std::collections::BTreeMap<std::path::PathBuf, Vec<String>>,
    >,
    /// #7985: per file and name, whether a macro invocation may define an
    /// item of that name.
    macro_defined: crate::analysis::sync_memo::SyncMemo<
        std::collections::BTreeMap<(std::path::PathBuf, String), bool>,
    >,
    /// Each file's macro sites, parsed once however many names ask.
    macro_sites: crate::analysis::sync_memo::SyncMemo<
        std::collections::BTreeMap<
            std::path::PathBuf,
            std::sync::Arc<super::macro_item_names::MacroSites>,
        >,
    >,
}

impl FileUseStatements {
    /// #7985: whether a macro in `source` may define an item named
    /// `callee`, which makes a bare call of the name ambiguous exactly as a
    /// foreign import does. Scanned once per file and name.
    pub(in crate::analysis) fn macro_may_define_callee_name(
        &self,
        file: &std::path::Path,
        source: &str,
        callee: &str,
    ) -> bool {
        let file = file.to_path_buf();
        let key = (file.clone(), callee.to_string());
        if let Some(known) = self.macro_defined.borrow().get(&key) {
            return *known;
        }
        // Build the scan outside the memo lock: a full-file parse behind the
        // guard would serialize workers that first query different files.
        let sites = self
            .macro_sites
            .get_or_build(&file, || super::macro_item_names::MacroSites::scan(source));
        let defined = sites.may_define(callee);
        self.macro_defined.borrow_mut().insert(key, defined);
        defined
    }

    /// `use_statements_import_foreign_callee_name` over `source`'s statements,
    /// scanning `source` only on the first query for `file`. Every caller
    /// must pass the indexed source that `file` resolves to.
    pub(in crate::analysis) fn imports_foreign_callee_name(
        &self,
        file: &std::path::Path,
        source: &str,
        callee: &str,
        crate_names: &std::collections::BTreeSet<String>,
    ) -> bool {
        if callee.is_empty() {
            return false;
        }
        if let Some(statements) = self.by_file.borrow().get(file) {
            return use_statements_import_foreign_callee_name(statements, callee, crate_names);
        }
        let statements = file_use_statements(source);
        let imports = use_statements_import_foreign_callee_name(&statements, callee, crate_names);
        self.by_file
            .borrow_mut()
            .insert(file.to_path_buf(), statements);
        imports
    }
}

/// Every `use` declaration in a (masked) source, at any brace depth: the
/// statement runs from a whole-word `use` keyword to its terminating `;`
/// (a `use` path or brace list cannot contain `;`, and comments/strings
/// are already masked, so a masked-out `use` inside a string or comment
/// never appears). Consuming each statement whole keeps a later
/// same-tuned text inside one import from re-matching.
fn all_use_statements(masked: &str) -> Vec<String> {
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let use_starts = bytes[index] == b'u'
            && bytes.get(index + 1) == Some(&b's')
            && bytes.get(index + 2) == Some(&b'e')
            && (index == 0 || !is_ident_byte(bytes[index - 1]))
            // A raw identifier `r#use` is not the keyword (#7936).
            && !(index >= 2 && bytes[index - 1] == b'#' && bytes[index - 2] == b'r')
            && bytes[index + 3..]
                .first()
                .is_some_and(|byte| byte.is_ascii_whitespace());
        if use_starts {
            let mut end = index;
            while end < bytes.len() && bytes[end] != b';' {
                end += 1;
            }
            if end < bytes.len() {
                out.push(masked[index..=end].to_string());
                index = end + 1;
                continue;
            }
        }
        index += 1;
    }
    out
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The first path segment of a `use` statement (the keyword is still
/// present): `use crate::x::y;` -> `crate`, `use a::b::{c};` -> `a`. An
/// empty segment (a brace-rooted `use {..};`) signals no path prefix.
pub(in crate::analysis::classify) fn use_statement_first_segment(statement: &str) -> Option<&str> {
    let rest = statement.trim_start().strip_prefix("use")?;
    // `use ::name::..` roots the path at the extern crate `name`, the same
    // crate `use name::..` names.
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("::").map_or(rest, str::trim_start);
    let end = rest
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Whether the `use` statement binds `callee` as an imported item: the
/// terminal `::` segment of a brace-less path, or any brace-list item
/// (nested brace lists recurse). `as` renames bind the alias; `*` and
/// `self` bind nothing nameable here.
pub(in crate::analysis::classify) fn use_statement_binds_name(
    statement: &str,
    callee: &str,
) -> bool {
    let Some(rest) = statement.trim_start().strip_prefix("use") else {
        return false;
    };
    use_items_bind(rest.trim_start(), callee, ImportMatch::Binding)
}

/// What a `use` item is matched on: the name it binds in the importing
/// scope, or the item it imports (`use p::Buf as _;` imports `Buf` without
/// binding the name, which still brings a trait's methods into scope).
#[derive(Clone, Copy)]
enum ImportMatch {
    Binding,
    Item,
}

/// Whether `source` imports the item `name` through a `use` path rooted in
/// this workspace (`crate`, `self`, `super`, or a workspace package), at
/// any depth (#4478). Glob imports are not read: they prove nothing about
/// which items they bring in.
/// Whether a foreign glob `use` in `source` makes a bare call of `callee`
/// ambiguous when the file does not explicitly import that callee from the
/// workspace (#8053, #3731 glob residual). Own-crate globs (`use crate::*`,
/// `use self::*`, `use this_package::*`) do not defeat.
pub(in crate::analysis) fn file_foreign_glob_defeats_bare_callee_name(
    source: &str,
    callee: &str,
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    if file_imports_own_item_mode(source, callee, crate_names, ImportMatch::Binding) {
        return false;
    }
    flattened_use_paths(source).iter().any(|import| {
        let path = import.path.as_str();
        if !path.ends_with('*') {
            return false;
        }
        let Some(prefix) = path.strip_suffix("::*").or_else(|| path.strip_suffix('*')) else {
            return true;
        };
        let Some(first_segment) = prefix
            .split("::")
            .next()
            .filter(|segment| !segment.is_empty())
        else {
            return true;
        };
        first_segment != "crate"
            && first_segment != "self"
            && first_segment != "super"
            && !crate_names
                .iter()
                .any(|name| name == first_segment || crate_identifier(name) == first_segment)
    })
}

pub(in crate::analysis) fn file_imports_own_item(
    source: &str,
    name: &str,
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    file_imports_own_item_mode(source, name, crate_names, ImportMatch::Item)
}

fn file_imports_own_item_mode(
    source: &str,
    name: &str,
    crate_names: &std::collections::BTreeSet<String>,
    mode: ImportMatch,
) -> bool {
    if name.is_empty() {
        return false;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    all_use_statements(&masked).iter().any(|statement| {
        let statement = statement.trim();
        let statement = statement.strip_suffix(';').unwrap_or(statement).trim_end();
        let Some(first_segment) = use_statement_first_segment(statement) else {
            return false;
        };
        let own = first_segment == "crate"
            || first_segment == "self"
            || first_segment == "super"
            || crate_names.iter().any(|crate_name| {
                crate_name == first_segment || crate_identifier(crate_name) == first_segment
            });
        own && statement
            .trim_start()
            .strip_prefix("use")
            .is_some_and(|rest| use_items_bind(rest.trim_start(), name, mode))
    })
}

/// Whether one comma-separated `use` item group binds `callee`. An item is
/// a `::`-separated path that may end in a brace list; the binding of a
/// brace-less item is its terminal segment (respecting `as` renames), and
/// brace-list items recurse.
fn use_items_bind(items: &str, callee: &str, mode: ImportMatch) -> bool {
    for item in split_top_level_commas(items) {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        match item.find('{') {
            None => {
                if braceless_item_binds(item, callee, mode) {
                    return true;
                }
            }
            Some(open) => {
                if let Some(close) = matching_brace_close(item, open)
                    && use_items_bind(&item[open + 1..close], callee, mode)
                {
                    return true;
                }
            }
        }
    }
    false
}

/// The binding name of a brace-less import item: its terminal `::`
/// segment, with `callee as alias` renames resolving to the alias.
fn braceless_item_binds(item: &str, callee: &str, mode: ImportMatch) -> bool {
    let terminal = item.rsplit("::").next().unwrap_or(item).trim();
    let mut parts = terminal.split_whitespace();
    let name = parts.next().unwrap_or("");
    if matches!(mode, ImportMatch::Binding) && parts.next() == Some("as") {
        return parts.next() == Some(callee);
    }
    name == callee && name != "*" && name != "self"
}

/// The comma-separated top-level (depth-0) slices of an item list.
fn split_top_level_commas(items: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, character) in items.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&items[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    out.push(&items[start..]);
    out
}

/// The byte offset of the `}` closing the `{` at `open`, or `None`.
fn matching_brace_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (index, character) in text[open..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the changed expression is a wrapper error seam: a `map_err`
/// conversion over a callee result whose error identity the seam expression
/// itself does not spell out (no `Err(..)` construction). This is the #3700
/// boxed-wrapper shape — `try_parse_summary(raw).map_err(Into::into)` — where
/// the propagated variant lives in the callee, not in the changed line.
pub(in crate::analysis) fn wrapper_error_seam_expression(expressions: &[&str]) -> bool {
    expressions
        .iter()
        .any(|expression| last_top_level_map_err_dot(expression).is_some())
}

/// Strips grouping that wraps the ENTIRE expression — balanced `(..)` and
/// `{..}` pairs whose opener is the first character and whose closer is the
/// last — repeatedly (`(try_x(raw).map_err(Into::into));` -> the inner
/// conversion, #3714 round-2 review, devin hGdAZ). Grouping that does NOT
/// span the whole expression (`(a) + (b.map_err(f))`) is left in place:
/// those shapes fail closed instead of crediting an ambiguous conversion.
pub(in crate::analysis) fn without_harmless_outer_groups(expression: &str) -> &str {
    // A trailing statement semicolon must not defeat the group-span check.
    let mut working = expression.trim();
    if let Some(stripped) = working.strip_suffix(';') {
        working = stripped.trim_end();
    }
    loop {
        let bytes = working.as_bytes();
        if bytes.first() != Some(&b'(') && bytes.first() != Some(&b'{') {
            return working;
        }
        let opener = bytes[0];
        let closer = if opener == b'(' { b')' } else { b'}' };
        let mut depth = 0isize;
        let mut matched = false;
        for (index, byte) in bytes.iter().enumerate() {
            if *byte == opener {
                depth += 1;
            } else if *byte == closer {
                depth -= 1;
                if depth == 0 {
                    matched = index == bytes.len() - 1;
                    break;
                }
            }
        }
        if !matched {
            return working;
        }
        working = &working[1..working.len() - 1];
        working = working.trim();
    }
}

/// The byte index of the `.` opening the LAST top-level `.map_err(..)`
/// conversion in `expression`. Top-level means bracket depth zero, with
/// string literals, char literals, and lifetimes skipped (a `'` that does
/// not close as a character literal is a lifetime or loop label, not a
/// literal — #3714 round-2 review, devin hDRNH). Single shared authority
/// for wrapper-seam detection (decision.rs, the limitation limiter, and
/// the #3714 related-test attribution) so syntax fixes cannot make the
/// paths disagree (#3714 round-2 review, devin hDRP-). `None` when no
/// `.map_err(..)` conversion opens at depth zero.
pub(in crate::analysis) fn last_top_level_map_err_dot(expression: &str) -> Option<usize> {
    let expression = without_harmless_outer_groups(expression);
    let bytes = expression.as_bytes();
    let mut depth = 0isize;
    let mut in_string = false;
    let mut in_char = false;
    let mut escaped = false;
    let mut last = None;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if in_char {
            if escaped {
                escaped = false;
            } else if byte == b'\'' {
                in_char = false;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'\'' => {
                // A quote opens a char literal only in the `'x'` and
                // `'\x'` forms; lifetimes (`'_`, `'a`, `'ctx`) and loop
                // labels have no closing quote and are skipped.
                let tail = &bytes[index + 1..];
                let opens_char = (tail.first() == Some(&b'\\') && tail.get(2) == Some(&b'\''))
                    || tail.first() == Some(&b'\'')
                    || (tail
                        .first()
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                        && tail.get(1) == Some(&b'\''));
                if opens_char {
                    in_char = true;
                }
                index += 1;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'.' if depth == 0 => {
                let rest = &expression[index + 1..];
                let name = rest.trim_start();
                if let Some(after_name) = name.strip_prefix("map_err") {
                    let token_is_whole = after_name
                        .chars()
                        .next()
                        .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
                    let followed_by_call = after_name.trim_start().starts_with('(');
                    if token_is_whole && followed_by_call {
                        last = Some(index);
                    }
                }
            }
            _ => {}
        }
        index += 1;
    }
    last
}

/// Establish the wrapper-to-variant binding for a wrapper error seam.
///
/// The seam's changed expression carries no parseable variant, so the
/// propagated variant identity must come from a witness whose exact-variant
/// pin demonstrably constrains the callee's own result: a related test that
/// calls the seam's callee, where the `matches!` scrutinee either calls the
/// callee directly or names a variable bound from a callee call in the test
/// body. The stored identity is the qualified `Enum::Variant` path, so equal
/// terminal variant names from different enums cannot align. A witness that
/// only calls the wrapper, only names a variant in message text, or pins a
/// variant against another call establishes nothing (#3700).
/// Check whether `text` contains `token` as a whole word — delimited by
/// non-identifier characters (or string boundaries) on both sides. This
/// replaces the old `token.len() > 3` gate, which filtered out short tokens
/// like `id`, `key`, `sum` entirely. With word-boundary matching, a short
/// token matches `result.id` or `id == 42` but NOT `provider` or `middle`
/// (#2397).
///
/// Uses `is_ident_char` (alphanumeric + underscore) for boundary checks,
/// matching Rust identifier rules: `_` is part of an identifier, so `err`
/// does NOT match inside `is_err`.
pub(in crate::analysis) fn contains_as_whole_word(text: &str, token: &str) -> bool {
    fn is_ident_char(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || byte == b'_'
    }
    if token.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = text[start..].find(token) {
        let abs_pos = start + pos;
        let end_pos = abs_pos + token.len();
        let before_ok = abs_pos == 0 || !is_ident_char(text.as_bytes()[abs_pos - 1]);
        let after_ok = end_pos >= text.len() || !is_ident_char(text.as_bytes()[end_pos]);
        if before_ok && after_ok {
            return true;
        }
        // Step past the match's first char, not one byte: a token that starts
        // with a multibyte char would otherwise leave `start` inside it.
        start = abs_pos + token.chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Every recognized oracle is proximity-only, and at least one reaching test
/// has neither a recognized nor a refused assertion. Read admitted reveal
/// rows, never raw assertion counts or a truncated display window.
pub(in crate::analysis) fn only_proximity_oracles(related: &[RelatedTest]) -> bool {
    let mut direct_seen = false;
    let mut proximity_oracle_seen = false;
    for related in related.iter().filter(|related| related.is_contributing()) {
        let direct = related.relation_reason.is_some_and(|reason| {
            !super::is_proximity_only(reason) && reason != RelationReason::OwnerNamedTest
        });
        if related.relation_reason.is_none() || direct {
            if related.oracle.is_some()
                || related
                    .miss
                    .is_some_and(RelatedTestMiss::is_assertion_refusal_miss)
            {
                return false;
            }
            direct_seen |= direct;
        } else if related.oracle.is_some() {
            proximity_oracle_seen = true;
        }
    }
    direct_seen && proximity_oracle_seen
}

/// Dedup, rank and cap the related-test rows.
///
/// #8387: tests the diff touches may now lead the capped render window ahead
/// of untouched tests in the same confidence tier, so the primary related
/// test and the repair target can change by design. No row is added or
/// lifted a tier. Test-only wrapper: production passes the #9175 owner-call
/// signal through `finalize_related_tests_with_owner_calls`.
#[cfg(test)]
fn finalize_related_tests(
    related: Vec<RelatedTest>,
    diff_touched: Option<&super::DiffTouchedTests>,
) -> (Vec<RelatedTest>, usize) {
    finalize_related_tests_with_owner_calls(
        related,
        diff_touched,
        &std::collections::BTreeSet::new(),
    )
}

/// Identity of a related-test row for the owner-call retention signal.
type OwnerCallKey = (std::path::PathBuf, usize, String);

/// #9175: tests whose relation was demoted to `weak_token_substring` (the
/// receiver type is unresolved among same-named owners) but whose captured
/// calls include the owner's bare name. The demotion stays: the row keeps
/// its `weak_token_substring`/`low` disclosure and credits no oracle. The
/// signal only decides which rows the render cap retains (see
/// `retain_owner_calling_rows`); it never changes ranking or row 0.
fn owner_call_demoted_rows(
    probe: &Probe,
    related_tests: &[(&TestSummary, RelationReason)],
) -> std::collections::BTreeSet<OwnerCallKey> {
    let Some(owner) = probe
        .owner
        .as_ref()
        .and_then(|symbol| symbol.0.rsplit("::").next())
        .filter(|name| !name.is_empty())
    else {
        return std::collections::BTreeSet::new();
    };
    related_tests
        .iter()
        .filter(|(test, reason)| {
            *reason == RelationReason::WeakTokenSubstring
                && test.calls.iter().any(|call| call.name == owner)
        })
        .map(|(test, _)| (test.file.clone(), test.start_line, test.name.clone()))
        .collect()
}

/// #15026: rows whose test calls the owner, or a function that calls it
/// within the caller walk's depth. Within one confidence tier they lead the
/// window ahead of name order, so a same-file test that calls the owner's
/// wrapper is listed before an unrelated test that only shares the file.
/// Ranking only: no row is added, dropped or lifted a tier.
fn near_owner_rows(
    probe: &Probe,
    related_tests: &[(&TestSummary, RelationReason)],
    calls_owner_caller: &dyn Fn(&TestSummary) -> bool,
) -> std::collections::BTreeSet<OwnerCallKey> {
    let owner = probe
        .owner
        .as_ref()
        .and_then(|symbol| symbol.0.rsplit("::").next())
        .filter(|name| !name.is_empty());
    related_tests
        .iter()
        .filter(|(test, _)| {
            owner.is_some_and(|owner| test.calls.iter().any(|call| call.name == owner))
                || calls_owner_caller(test)
        })
        .map(|(test, _)| (test.file.clone(), test.start_line, test.name.clone()))
        .collect()
}

/// A medium row linked only by file or module proximity: no call to the
/// owner was found for it.
fn is_location_only_row(test: &RelatedTest) -> bool {
    matches!(
        test.relation_reason,
        Some(RelationReason::SameTestFile | RelationReason::SameModule)
    ) && related_test_rank(test) == 2
}

/// #9175: when the render cap cut rows, let demoted rows whose test calls the
/// owner replace the trailing file-location-only rows of the window, one for
/// one. Row 0 never changes and the window length, the total, and the
/// relative order within the surviving rows are unchanged. Lifted rows keep
/// their `weak_token_substring`/`low`/`no_call_path` disclosure and are
/// inserted ahead of every surviving non-primary location-only row (after any
/// non-location rows that precede the first of them) and never at index 0, so
/// a file-location link never outranks a row whose owner call was read and
/// the primary related test (and the fix site derived from it) is what it was
/// without the signal. The displaced rows are the last location-only rows, so
/// a medium non-location row sitting after them shifts up. Only rows in the oracle partition are lifted; an unmatched
/// (`assertion_not_observing`) demoted row is still packed only into free
/// slots. Rows are keyed by file, start line and test name.
fn retain_owner_calling_rows(
    window: &mut Vec<RelatedTest>,
    ranked: &[RelatedTest],
    owner_calls: &std::collections::BTreeSet<OwnerCallKey>,
) {
    retain_signalled_rows(window, ranked, &|test: &RelatedTest| {
        test.relation_reason == Some(RelationReason::WeakTokenSubstring)
            && owner_calls.contains(&(test.file.clone(), test.line, test.name.clone()))
    });
}

/// #12098: an owner-named row whose oracle is too weak to tell the old value
/// from the new (`weak` or `smoke`) is the row `triage::weak_assertion_row`
/// reads. It ties the file/module-proximity rows on confidence, so when the
/// render cap cut rows, name order alone could leave it behind eight proximity
/// rows that never name the owner. Lift it by the same rules as
/// [`retain_owner_calling_rows`]: it replaces trailing location-only rows one
/// for one, never takes row 0, and changes neither the window length nor the
/// total. No row is rescored or re-tiered. A strong-oracle owner-named row and
/// a proximity row are not lifted.
fn retain_owner_named_weak_rows(window: &mut Vec<RelatedTest>, ranked: &[RelatedTest]) {
    retain_signalled_rows(window, ranked, &|test: &RelatedTest| {
        test.relation_reason == Some(RelationReason::OwnerNamedTest)
            && matches!(
                test.oracle_strength,
                crate::domain::OracleStrength::Weak | crate::domain::OracleStrength::Smoke
            )
    });
}

fn retain_signalled_rows(
    window: &mut Vec<RelatedTest>,
    ranked: &[RelatedTest],
    signalled: &dyn Fn(&RelatedTest) -> bool,
) {
    // A signalled test already in the window but behind location-only rows
    // moves up to just ahead of the first of them (its first row only; no row
    // is added or evicted).
    if let Some(first_location) = window
        .iter()
        .skip(1)
        .position(is_location_only_row)
        .map(|position| position + 1)
    {
        let identity = |test: &RelatedTest| (test.file.clone(), test.line, test.name.clone());
        let ahead: std::collections::BTreeSet<OwnerCallKey> = window[..first_location]
            .iter()
            .filter(|test| signalled(test))
            .map(identity)
            .collect();
        let mut moving = std::collections::BTreeSet::new();
        let mut indices = Vec::new();
        for (index, test) in window.iter().enumerate().skip(first_location + 1) {
            if signalled(test) && !ahead.contains(&identity(test)) && moving.insert(identity(test))
            {
                indices.push(index);
            }
        }
        // Remove from the highest index down so earlier indices stay valid,
        // then restore the original relative order.
        let mut moved: Vec<RelatedTest> = indices
            .iter()
            .rev()
            .map(|index| window.remove(*index))
            .collect();
        moved.reverse();
        window.splice(first_location..first_location, moved);
    }
    // Candidates are chosen by test identity, seeded with the tests already
    // in the window, and each absent test contributes only its first ranked
    // row: extra assertions of one test must not evict distinct tests (the
    // unique-tests-first contract of `pack_unique_tests_first`, #4760).
    let identity = |test: &RelatedTest| (test.file.clone(), test.line, test.name.clone());
    let mut seen: std::collections::BTreeSet<OwnerCallKey> = window.iter().map(identity).collect();
    let lifted: Vec<RelatedTest> = ranked
        .iter()
        .filter(|test| signalled(test) && seen.insert(identity(test)))
        .cloned()
        .collect();
    let replaceable = window
        .iter()
        .skip(1)
        .filter(|t| is_location_only_row(t))
        .count();
    let mut to_remove = lifted.len().min(replaceable);
    if to_remove == 0 {
        return;
    }
    let take = to_remove;
    let mut index = window.len();
    while index > 1 && to_remove > 0 {
        index -= 1;
        if is_location_only_row(&window[index]) {
            window.remove(index);
            to_remove -= 1;
        }
    }
    // Ahead of every surviving non-primary location-only row, so a file
    // location link never outranks a row whose owner call was read.
    let at = window
        .iter()
        .skip(1)
        .position(is_location_only_row)
        .map_or(window.len(), |first| first + 1);
    window.splice(at..at, lifted.into_iter().take(take));
}

#[cfg(test)]
fn finalize_related_tests_with_owner_calls(
    related: Vec<RelatedTest>,
    diff_touched: Option<&super::DiffTouchedTests>,
    owner_calls: &std::collections::BTreeSet<OwnerCallKey>,
) -> (Vec<RelatedTest>, usize) {
    let (rows, total, _) = finalize_related_tests_with_direct_rows(
        related,
        diff_touched,
        owner_calls,
        &std::collections::BTreeSet::new(),
    );
    (rows, total)
}

fn finalize_related_tests_with_direct_rows(
    mut related: Vec<RelatedTest>,
    diff_touched: Option<&super::DiffTouchedTests>,
    owner_calls: &std::collections::BTreeSet<OwnerCallKey>,
    near_owner: &std::collections::BTreeSet<OwnerCallKey>,
) -> (Vec<RelatedTest>, usize, Vec<RelatedTest>) {
    related.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    // One test is its name, file and start line (#9567): a same-named test
    // elsewhere is another test whose assertions must still be read.
    related.dedup_by(|a, b| {
        a.name == b.name && a.file == b.file && a.line == b.line && a.oracle == b.oracle
    });
    // Renderers present the first entry as the primary related test, so the
    // strongest relation leads. The sort is stable: name and line order holds
    // within one confidence tier, and the dedup above is unchanged.
    //
    // #8387: within one confidence tier a test the diff itself adds or
    // changes leads, ahead of name order and ahead of the render cap below.
    // A test counts as touched when the diff adds a line inside its span
    // (`line` is its start line; matching is span-aware). Ranking only: no
    // row is added or lifted a tier.
    let touched = |test: &RelatedTest| {
        diff_touched.is_some_and(|touched| touched.touches(&test.file, test.line))
    };
    // #15026: then a test that calls the owner or one of its callers leads
    // a test linked only by file or name, ahead of name order.
    let near = |test: &RelatedTest| {
        near_owner.contains(&(test.file.clone(), test.line, test.name.clone()))
    };
    // The near key clones a row identity, so it is computed once per row;
    // `sort_by_cached_key` is stable like `sort_by_key`.
    related.sort_by_cached_key(|test| {
        (
            std::cmp::Reverse(related_test_rank(test)),
            !touched(test),
            !near(test),
        )
    });
    // #5344: tests listed only as examined misses are packed separately and
    // only into slots the oracle rows leave free, so the oracle rows, their
    // order and their packing are exactly what they were before misses were
    // listed. Downstream selection (exact-oracle alignment, fix sites, repair
    // readiness) reads this window.
    let (mut oracle_rows, unmatched): (Vec<_>, Vec<_>) =
        related.into_iter().partition(|test| test.is_contributing());
    // #8386: a bare `.unwrap()`/`.expect()` setup statement is not the
    // decisive oracle when the same test also has a real matched assertion;
    // listing both rows quoted the setup as a "smoke only" miss beside the
    // test's actual assertion. The row is dropped only in that case, so a
    // test whose sole oracle is the unwrap/expect stays listed as smoke.
    drop_setup_unwrap_rows_beside_assertions(&mut oracle_rows);
    // Same post-dedup row unit as before; retain the total separately without
    // exposing discarded rows to downstream evidence/target selection.
    let matched_total = oracle_rows.len() + unmatched.len();
    let mut seen_direct = std::collections::BTreeSet::new();
    let direct_rows = oracle_rows
        .iter()
        .chain(&unmatched)
        .filter(|row| row.relation_reason == Some(RelationReason::DirectOwnerCall))
        .filter(|row| seen_direct.insert((row.name.clone(), row.file.clone(), row.line)))
        .cloned()
        .collect();
    // JSON/human renderers cap at eight rows. When one test's assertions would
    // fill that window, unique tests go first (#4760). Under the cap, keep
    // per-assertion rows so existing goldens and #1728 witnesses stay intact.
    if oracle_rows.len() > RELATED_TESTS_RENDER_CAP {
        let ranked = oracle_rows.clone();
        oracle_rows = pack_unique_tests_first(oracle_rows, RELATED_TESTS_RENDER_CAP);
        if !owner_calls.is_empty() {
            retain_owner_calling_rows(&mut oracle_rows, &ranked, owner_calls);
        }
        retain_owner_named_weak_rows(&mut oracle_rows, &ranked);
    }
    let free = RELATED_TESTS_RENDER_CAP.saturating_sub(oracle_rows.len());
    oracle_rows.extend(unmatched.into_iter().take(free));
    (oracle_rows, matched_total, direct_rows)
}

pub(in crate::analysis) const RELATED_TESTS_RENDER_CAP: usize = 8;

/// True for an extracted smoke row whose text is a bare `x.unwrap()` or
/// `x.expect("..")` statement rather than an assertion macro. Such a row is
/// test setup that the extractor counts as a smoke check (#8386).
fn is_bare_unwrap_expect_row(test: &RelatedTest) -> bool {
    if test.oracle_kind != OracleKind::SmokeOnly || test.oracle_strength != OracleStrength::Smoke {
        return false;
    }
    let Some(text) = test.oracle.as_deref() else {
        return false;
    };
    let Some(text) = join_method_chain_lines(text.trim().trim_end_matches(';').trim_end()) else {
        return false;
    };
    let text = text.as_str();
    !text.contains("assert")
        && !text.contains("matches!")
        && (text.ends_with(".unwrap()") || ends_with_expect_of_one_literal(text))
}

/// Joins a statement written over several lines into one line, but only when
/// it is a plain method chain: every line after the first begins with `.`
/// (a builder chain such as `Dfa::builder()\n    .configure(..)\n    .build(..)`).
/// Any other multi-line text returns `None`, so it is never mistaken for
/// setup (#9122).
fn join_method_chain_lines(text: &str) -> Option<String> {
    let mut lines = text.lines();
    let mut joined = lines.next()?.trim().to_string();
    for line in lines {
        let line = line.trim();
        if !line.starts_with('.') {
            return None;
        }
        joined.push_str(line);
    }
    Some(joined)
}

/// `recv.expect("message")`, where the argument is exactly one string
/// literal. Anything else (a chained call, an escaped quote) stays a row.
fn ends_with_expect_of_one_literal(text: &str) -> bool {
    let Some((_, rest)) = text.rsplit_once(".expect(") else {
        return false;
    };
    rest.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix("\")"))
        .is_some_and(|message| !message.contains(['"', '\\']))
}

/// Remove bare unwrap/expect setup rows from tests that also have another
/// matched oracle row, so each such test reports its real assertion alone.
fn drop_setup_unwrap_rows_beside_assertions(rows: &mut Vec<RelatedTest>) {
    let with_real_oracle: std::collections::BTreeSet<(String, std::path::PathBuf, usize)> = rows
        .iter()
        .filter(|test| test.oracle.is_some() && !is_bare_unwrap_expect_row(test))
        .map(|test| (test.name.clone(), test.file.clone(), test.line))
        .collect();
    if with_real_oracle.is_empty() {
        return;
    }
    rows.retain(|test| {
        !(is_bare_unwrap_expect_row(test)
            && with_real_oracle.contains(&(test.name.clone(), test.file.clone(), test.line)))
    });
}

fn pack_unique_tests_first(related: Vec<RelatedTest>, cap: usize) -> Vec<RelatedTest> {
    let mut packed = Vec::with_capacity(cap.min(related.len()));
    let mut seen = std::collections::BTreeSet::new();
    for test in &related {
        if packed.len() >= cap {
            break;
        }
        let key = (test.name.as_str(), test.file.as_path(), test.line);
        if seen.insert(key) {
            packed.push(test.clone());
        }
    }
    for test in &related {
        if packed.len() >= cap {
            break;
        }
        if packed.iter().any(|kept| {
            kept.name == test.name
                && kept.file == test.file
                && kept.line == test.line
                && kept.oracle == test.oracle
        }) {
            continue;
        }
        packed.push(test.clone());
    }
    packed
}

/// Sort rank of an emitted related test: higher relation confidence ranks
/// first; an unknown relation origin ranks with `Opaque`.
fn related_test_rank(test: &RelatedTest) -> u8 {
    match test.relation_confidence {
        Some(RelationConfidence::High) => 3,
        Some(RelationConfidence::Medium) => 2,
        Some(RelationConfidence::Low) => 1,
        Some(RelationConfidence::Opaque) | None => 0,
    }
}

/// Which relations may supply a credited oracle: a name-only relation
/// (`WeakTokenSubstring`, `OwnerNamedTest`) may not while any related test
/// bears reach, and a `WeakTokenSubstring` relation (a test whose name merely
/// shares a token with the changed code) never may, even alone: with no
/// reaching test its assertions belong to other functions (#9169). Shared with the RIPR-SPEC-0240 refusal scope, which must judge
/// exactly the tests that could have credited the refused assertions.
pub(in crate::analysis) fn oracle_crediting_relations(
    related_tests: &[(&TestSummary, RelationReason)],
) -> impl Fn(RelationReason) -> bool + use<> {
    let reach_bearing_related = related_tests
        .iter()
        .any(|(_, reason)| !is_name_only_relation(*reason) && !is_proximity_only(*reason));
    move |reason| {
        reason != RelationReason::WeakTokenSubstring
            && !(reach_bearing_related && is_name_only_relation(reason))
    }
}

/// A relation made only by the test's name or path (a changed token, the
/// owner's name), with no captured call, helper chain or assertion affinity.
fn is_name_only_relation(reason: RelationReason) -> bool {
    matches!(
        reason,
        RelationReason::WeakTokenSubstring | RelationReason::OwnerNamedTest
    )
}

pub(in crate::analysis) const ASSERTION_CONTEXT_UNESTABLISHED: &str =
    crate::domain::ASSERTION_CONTEXT_UNESTABLISHED;

/// The discriminate summary paired with [`ASSERTION_CONTEXT_UNESTABLISHED`].
pub(in crate::analysis) const ASSERTION_CONTEXT_UNESTABLISHED_DISCRIMINATE_SUMMARY: &str = "No statically established assertion can discriminate the changed behavior; execution or macro binding is unestablished (rust_assertion_context_unestablished)";

/// The observe summary when related tests exist but none has an assertion
/// that observes the change.
pub(in crate::analysis) const NO_OBSERVING_ASSERTION_SUMMARY: &str = "Related tests were found, but no assertion appears to observe the changed value, error, field, or effect";

/// The discriminate summary when no related test has any oracle.
pub(in crate::analysis) const NO_ASSERTION_DISCRIMINATE_SUMMARY: &str =
    "No assertion found on related tests";

fn build_observe_evidence(matched_any: bool, refused_context: bool) -> StageEvidence {
    if matched_any {
        StageEvidence::new(
            StageState::Yes,
            Confidence::Medium,
            "A related test observes a value or effect near the changed behavior",
        )
    } else {
        StageEvidence::new(
            StageState::No,
            Confidence::Medium,
            if refused_context {
                ASSERTION_CONTEXT_UNESTABLISHED
            } else {
                NO_OBSERVING_ASSERTION_SUMMARY
            },
        )
    }
}

fn build_discriminate_evidence(
    strongest: &OracleStrength,
    strongest_kind: &OracleKind,
    family: &ProbeFamily,
    observation_unverified: bool,
    proximity_only: bool,
) -> StageEvidence {
    // For families that require token confirmation (MatchArm, ReturnValue,
    // FieldConstruction, SideEffect, CallDeletion), a family_match or
    // assertion_count==1 alone cannot confirm that an assertion observes *this*
    // specific changed sub-expression. Without a token_match, downgrade to Weak
    // so classify() emits weakly_exposed (observation_unverified). A probe
    // with a token_match stays exposed.
    if observation_unverified {
        return StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            "Discriminator unconfirmed: no assertion text references this probe's changed expression (observation_unverified)",
        );
    }
    // #9122: an error-variant kind names the error the changed behavior
    // returns. A test linked only by file or module location is credited for
    // strength, but its `matches!(.., Err(..))` pins a variant on another
    // function's result, which says nothing about a changed predicate, a
    // call or a field. Name no kind rather than one the linked evidence does
    // not show; grading is unchanged. Families whose change can itself be an
    // error variant (`ErrorPath`, `MatchArm`, `ReturnValue`,
    // `FieldConstruction`) keep the established wording.
    if proximity_only
        && matches!(strongest, OracleStrength::Strong)
        && matches!(
            strongest_kind,
            OracleKind::ExactErrorVariant | OracleKind::GuardedResultMatch
        )
        && !matches!(
            family,
            ProbeFamily::ErrorPath
                | ProbeFamily::MatchArm
                | ProbeFamily::ReturnValue
                | ProbeFamily::FieldConstruction
        )
    {
        return StageEvidence::new(
            StageState::Yes,
            Confidence::Medium,
            "Strong oracle found: assertion kind not established (test linked by file, module or name proximity only)",
        );
    }
    match strongest {
        OracleStrength::Strong => StageEvidence::new(
            StageState::Yes,
            Confidence::Medium,
            match strongest_kind {
                OracleKind::ExactErrorVariant => {
                    "Strong oracle found: exact error variant assertion"
                }
                OracleKind::GuardedResultMatch => {
                    "Strong oracle found: guarded Result match over the changed owner's result"
                }
                OracleKind::WholeObjectEquality => {
                    "Strong oracle found: whole-object equality assertion"
                }
                _ => "Strong oracle found: exact value or pattern assertion",
            },
        ),
        OracleStrength::Medium => StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            match strongest_kind {
                OracleKind::Snapshot => {
                    "Medium oracle found: snapshot assertion observes the changed behavior"
                }
                OracleKind::MockExpectation => {
                    "Medium oracle found: mock or expectation observes the changed behavior"
                }
                OracleKind::GuardedResultMatch => {
                    "Medium oracle found: guarded Result match pins the error type, not an exact variant"
                }
                _ => "Medium oracle found: property or partial structural assertion",
            },
        ),
        OracleStrength::Weak => StageEvidence::new(
            StageState::Weak,
            Confidence::High,
            match (strongest_kind, family) {
                (OracleKind::BroadError, ProbeFamily::ErrorPath) => {
                    "Only broad error oracle found; is_err() does not discriminate exact error variants"
                }
                (OracleKind::BroadError, _) => {
                    "Only broad error oracle found; it may not discriminate the changed behavior exactly"
                }
                (OracleKind::RelationalCheck, _) => {
                    "Only relational oracle found; it may not discriminate the changed value exactly"
                }
                _ => {
                    "Only weak oracle found, such as a broad relational assertion or non-empty check"
                }
            },
        ),
        OracleStrength::Smoke => StageEvidence::new(
            StageState::Weak,
            Confidence::High,
            "Only smoke oracle found, such as unwrap/expect or execution without a discriminator",
        ),
        OracleStrength::None => StageEvidence::new(
            StageState::No,
            Confidence::Medium,
            NO_ASSERTION_DISCRIMINATE_SUMMARY,
        ),
        OracleStrength::Unknown => StageEvidence::new(
            StageState::Unknown,
            Confidence::Low,
            "Assertions exist, but oracle strength is unknown",
        ),
    }
}

/// Typed family/kind relationships are kept in data so the supported oracle
/// shapes can be audited without following nested family and kind matches.
/// Text heuristics remain below because they are intentionally conservative
/// fallback signals, not typed oracle classifications. `ProbeFamily::StaticUnknown`
/// has no typed relationships.
const ORACLE_FAMILY_MATCHES: &[(ProbeFamily, OracleKind)] = &[
    (ProbeFamily::ErrorPath, OracleKind::ExactErrorVariant),
    (ProbeFamily::ErrorPath, OracleKind::BroadError),
    (ProbeFamily::SideEffect, OracleKind::MockExpectation),
    (ProbeFamily::FieldConstruction, OracleKind::ExactValue),
    (
        ProbeFamily::FieldConstruction,
        OracleKind::WholeObjectEquality,
    ),
    (ProbeFamily::FieldConstruction, OracleKind::RelationalCheck),
    (ProbeFamily::FieldConstruction, OracleKind::Snapshot),
    (ProbeFamily::Predicate, OracleKind::ExactValue),
    (ProbeFamily::Predicate, OracleKind::RelationalCheck),
    (ProbeFamily::Predicate, OracleKind::ExactErrorVariant),
    (ProbeFamily::Predicate, OracleKind::Snapshot),
    (ProbeFamily::ReturnValue, OracleKind::ExactValue),
    (ProbeFamily::ReturnValue, OracleKind::WholeObjectEquality),
    (ProbeFamily::ReturnValue, OracleKind::RelationalCheck),
    (ProbeFamily::ReturnValue, OracleKind::Snapshot),
    (ProbeFamily::ReturnValue, OracleKind::SmokeOnly),
    (ProbeFamily::CallDeletion, OracleKind::MockExpectation),
    (ProbeFamily::CallDeletion, OracleKind::ExactValue),
    (ProbeFamily::CallDeletion, OracleKind::RelationalCheck),
    (ProbeFamily::CallDeletion, OracleKind::SmokeOnly),
    (ProbeFamily::MatchArm, OracleKind::ExactErrorVariant),
    (ProbeFamily::MatchArm, OracleKind::ExactValue),
    (ProbeFamily::MatchArm, OracleKind::RelationalCheck),
    (ProbeFamily::MatchArm, OracleKind::Snapshot),
];

/// Family-specific text fallbacks are typed separately from parsed
/// [`OracleKind`] relationships. They preserve support for conservative custom
/// assertion helpers while keeping text recognition in the assertion-pattern
/// owner rather than in reveal classification.
const ORACLE_FAMILY_TEXT_SHAPES: &[(ProbeFamily, OracleTextShape)] = &[
    (ProbeFamily::ErrorPath, OracleTextShape::ErrorPath),
    (ProbeFamily::SideEffect, OracleTextShape::SideEffect),
    (
        ProbeFamily::FieldConstruction,
        OracleTextShape::MemberAccess,
    ),
    (
        ProbeFamily::CallDeletion,
        OracleTextShape::AssertionOrExpectation,
    ),
];

/// Family-specific strength overrides. A missing entry preserves the
/// classifier's parsed assertion strength; entries are only for kinds whose
/// relative strength is fixed by the probe family.
const ORACLE_FAMILY_STRENGTH_OVERRIDES: &[(ProbeFamily, OracleKind, OracleStrength)] = &[
    (
        ProbeFamily::ErrorPath,
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::ErrorPath,
        OracleKind::SmokeOnly,
        OracleStrength::Smoke,
    ),
    (
        ProbeFamily::ReturnValue,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::ReturnValue,
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::ReturnValue,
        OracleKind::WholeObjectEquality,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::ReturnValue,
        OracleKind::SmokeOnly,
        OracleStrength::Smoke,
    ),
    (
        ProbeFamily::ReturnValue,
        OracleKind::Unknown,
        OracleStrength::Unknown,
    ),
    (
        ProbeFamily::Predicate,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::Predicate,
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::Predicate,
        OracleKind::WholeObjectEquality,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::Predicate,
        OracleKind::SmokeOnly,
        OracleStrength::Smoke,
    ),
    (
        ProbeFamily::Predicate,
        OracleKind::Unknown,
        OracleStrength::Unknown,
    ),
    (
        ProbeFamily::FieldConstruction,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::FieldConstruction,
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::FieldConstruction,
        OracleKind::WholeObjectEquality,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::FieldConstruction,
        OracleKind::SmokeOnly,
        OracleStrength::Smoke,
    ),
    (
        ProbeFamily::FieldConstruction,
        OracleKind::Unknown,
        OracleStrength::Unknown,
    ),
    (
        ProbeFamily::MatchArm,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::MatchArm,
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::MatchArm,
        OracleKind::WholeObjectEquality,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::MatchArm,
        OracleKind::SmokeOnly,
        OracleStrength::Smoke,
    ),
    (
        ProbeFamily::MatchArm,
        OracleKind::Unknown,
        OracleStrength::Unknown,
    ),
    (
        ProbeFamily::SideEffect,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::SideEffect,
        OracleKind::WholeObjectEquality,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::SideEffect,
        OracleKind::ExactErrorVariant,
        OracleStrength::Medium,
    ),
    (
        ProbeFamily::SideEffect,
        OracleKind::SmokeOnly,
        OracleStrength::Smoke,
    ),
    (
        ProbeFamily::SideEffect,
        OracleKind::Unknown,
        OracleStrength::Unknown,
    ),
    (
        ProbeFamily::CallDeletion,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::CallDeletion,
        OracleKind::WholeObjectEquality,
        OracleStrength::Strong,
    ),
    (
        ProbeFamily::CallDeletion,
        OracleKind::ExactErrorVariant,
        OracleStrength::Medium,
    ),
    (
        ProbeFamily::CallDeletion,
        OracleKind::SmokeOnly,
        OracleStrength::Smoke,
    ),
    (
        ProbeFamily::CallDeletion,
        OracleKind::Unknown,
        OracleStrength::Unknown,
    ),
    (
        ProbeFamily::StaticUnknown,
        OracleKind::Unknown,
        OracleStrength::Unknown,
    ),
];

fn oracle_matches_family(family: &ProbeFamily, assertion: &OracleFact) -> bool {
    let typed_match = ORACLE_FAMILY_MATCHES
        .iter()
        .any(|(rule_family, rule_kind)| rule_family == family && rule_kind == &assertion.kind);
    let text_shape_match = ORACLE_FAMILY_TEXT_SHAPES
        .iter()
        .any(|(rule_family, shape)| {
            rule_family == family && has_oracle_text_shape(&assertion.text, *shape)
        });
    typed_match || text_shape_match
}

fn probe_relative_oracle_strength(family: &ProbeFamily, assertion: &OracleFact) -> OracleStrength {
    if matches!(family, ProbeFamily::StaticUnknown) {
        return OracleStrength::Unknown;
    }
    let overridden = ORACLE_FAMILY_STRENGTH_OVERRIDES
        .iter()
        .find(|(rule_family, rule_kind, _)| rule_family == family && rule_kind == &assertion.kind)
        .map_or_else(
            || assertion.strength.clone(),
            |(_, _, strength)| strength.clone(),
        );
    // RIPR-SPEC-0231: no rule raises a strength. A family override may lower
    // the classifier's reading, but an assertion the classifier weakened
    // (`assert_ne!` against a struct literal keeps `whole_object_equality`
    // at weak) never comes back as strong because of its kind. Rule 1: an
    // inequality is never lifted above its classified strength, whatever
    // that strength is.
    // The rank comparison goes first: with no raising override there is
    // nothing to refuse, and reading the assertion text for an inequality is
    // the expensive operand. This runs once per (probe, related assertion),
    // and every unit test of a file is related to every changed owner in it,
    // so the text read was most of a large single-file diff (#11738).
    if overridden.rank() > assertion.strength.rank()
        && (matches!(
            assertion.strength,
            OracleStrength::Medium | OracleStrength::Weak | OracleStrength::Smoke
        ) || is_inequality_assertion(&assertion.text))
    {
        assertion.strength.clone()
    } else {
        overridden
    }
}

/// RIPR-SPEC-0231 decision 4: an exact owner pin (`assert_eq!`) needs the
/// classifier's strong reading. The one exception is RIPR-SPEC-0197's
/// bool-owner pin: `assert!(owner(..))` / `assert!(!owner(..))` stays the
/// classifier's weak `relational_check`, but on a `-> bool` owner it fixes
/// the whole two-valued result, and `owner_pin` alone admits that shape.
fn pin_strength_admits(assertion: &OracleFact) -> bool {
    matches!(assertion.kind, OracleKind::RelationalCheck)
        || is_inline_expect_snapshot(assertion)
        || assertion.strength == OracleStrength::Strong
}

/// #6578: a `snapshot` oracle the owner pin may raise is only the inline
/// `expect![[..]].assert_eq(..)` or golden-file `expect_file![..].assert_eq(..)`
/// comparison it reads like `assert_eq!`; an `insta` macro, `assert_debug_eq`
/// or any other text the classifier grades `snapshot` keeps its medium
/// strength.
pub(in crate::analysis) fn is_inline_expect_snapshot(assertion: &OracleFact) -> bool {
    matches!(assertion.kind, OracleKind::Snapshot)
        && assertion.text.contains("assert_eq")
        && super::owner_pin::inline_expect_operands(&assertion.text).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    mod sink_identity_tests;

    /// RIPR-SPEC-0228 rule 2: the field collection is read after the owner
    /// call on the same, unrebound binding; comments and strings never call.
    #[test]
    fn only_a_plain_pub_use_is_a_reexport() {
        let paths = flattened_pub_use_paths(
            "pub mod other;\npub use other::Counter;\nuse dep::Gauge;\npub(crate) use dep::Meter;\npub use a::{b, c as d};\n// pub use x::Y;\n",
        );
        let spelled: Vec<_> = paths
            .iter()
            .map(|item| (item.path.as_str(), item.alias.as_deref()))
            .collect();
        assert_eq!(
            spelled,
            [
                ("other::Counter", None),
                ("a::b", None),
                ("a::c", Some("d"))
            ]
        );
    }

    #[test]
    fn binding_untouched_after_owner_call_refuses_writes_between_call_and_read() {
        // The body starts at file line 10; the read sits on line 14.
        let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
        let untouched =
            |lines: &str| binding_untouched_after_owner_call(&body(lines), 10, "order", "add", 14);
        for kept in [
            "    let mut order = Order::new();\n    order.add(4);\n\n    assert_eq!(order.log, vec![4]);",
            // Plain field reads in an assertion between are not writes.
            "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.total, 4);\n    assert_eq!(order.log, vec![4]);",
            "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.tags, vec![]);\n    assert_eq!(order.log, vec![4]);",
            // Statements that do not name the binding.
            "    let mut order = Order::new();\n    order.add(4);\n    let expected = vec![4];\n    assert_eq!(order.log, expected);",
            // The result consumed by `unwrap`, `expect` or `?`.
            "    let mut order = Order::new();\n    order.add(4).unwrap();\n    order.add(5).expect(\"added\")?;\n    assert_eq!(order.log, vec![4, 5]);",
            // Further bare owner calls in the window.
            "    let mut order = Order::new();\n    order.add(1);\n    order.add(4);\n    assert_eq!(order.log, vec![1, 4]);",
        ] {
            assert!(untouched(kept), "{kept}");
        }
        for refused in [
            "    order.add(4);\n    order.log.clear();\n    order.log.push(4);\n    assert_eq!(order.log, vec![4]);",
            // A snapshot between two calls, however it is spelled.
            "    order.add(4);\n    let before = order.log.clone();\n    order.add(4);\n    assert_eq!(order.log, before);",
            "    order.add(4);\n    let before = if true { order.log.clone() } else { vec![] };\n    order.add(4);\n    assert_eq!(order.log, before);",
            "    order.add(4);\n    before.extend_from_slice(&order.log);\n    order.add(4);\n    assert_eq!(order.log, before);",
            "    order.add(1);\n    order.log.clear();\n    order.add(4);\n    assert_eq!(order.log, vec![4]);",
            // A later owner call whose arguments copy the binding.
            "    let mut order = Order::new();\n    order.add(4);\n    order.add((snap = order.log.clone(), 4).1);\n    assert_eq!(order.log, [snap.clone(), snap].concat());",
            // A later owner call that is not a bare statement.
            "    let mut order = Order::new();\n    order.add(1);\n    order.add(4).clear();\n    assert_eq!(order.log, vec![]);",
            "    let mut order = Order::new();\n    order.add(4);\n    order.log = vec![4];\n    assert_eq!(order.log, vec![4]);",
            "    let mut order = Order::new();\n    order.add(4);\n    let log = &mut order.log;\n    assert_eq!(order.log, vec![4]);",
            "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.log.pop(), Some(4));\n    assert_eq!(order.log, vec![4]);",
            "    let mut order = Order::new();\n    order.add(4);\n    normalize(&mut order);\n    assert_eq!(order.log, vec![4]);",
            // No call before the read, or only one that may not run.
            "    let mut order = Order::new();\n\n\n    assert_eq!(order.log, vec![4]);",
            "    let mut order = Order::new();\n    if false { order.add(4); }\n\n    assert_eq!(order.log, vec![4]);",
            // A chained or bound call result may write without naming `order`.
            "    let mut order = Order::new();\n    order.add(4).clear();\n\n    assert_eq!(order.log, vec![]);",
            "    let mut order = Order::new();\n    order.add(4).unwrap().clear();\n\n    assert_eq!(order.log, vec![]);",
            "    let mut order = Order::new();\n    let o = order.add(4);\n    o.log.clear();\n    assert_eq!(order.log, vec![]);",
            // A write earlier on the read line.
            "    let mut order = Order::new();\n    order.add(4);\n\n    order.log.clear(); assert_eq!(order.log, vec![]);",
            // Assertions that write, or are not plain assertions.
            "    let mut order = Order::new();\n    order.add(4);\n    assert!({ order.log[0] = 1; true });\n    assert_eq!(order.log, vec![1]);",
            "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.log[0], 4);\n    assert_eq!(order.log, vec![4]);",
            "    order.add(4);\n    assert!(match order { Order { ref mut log, .. } => { log.clear(); true } });\n\n    assert_eq!(order.log, vec![]);",
            "    let mut order = Order::new();\n    order.add(4);\n    assert!(reset(&mut (order)));\n    assert_eq!(order.log, vec![]);",
            "    let mut order = Order::new();\n    order.add(4);\n    assert_reset!(order);\n    assert_eq!(order.log, vec![]);",
            "    let mut order = Order::new();\n    order.add(4);\n    assert!(reset![1, order, 2], \"m\");\n    assert_eq!(order.log, vec![]);",
            "    let mut order = Order::new();\n    order.add(4);\n    assert!(my::vec![1, order, 2].is_empty());\n    assert_eq!(order.log, vec![]);",
        ] {
            assert!(!untouched(refused), "{refused}");
        }
    }

    /// #7688 review: a value built through the owner on another receiver
    /// may carry the changed value into the other side of the equality.
    #[test]
    fn owner_called_on_other_receiver_sees_every_other_owner_call() {
        let called = |lines: &str| {
            owner_called_on_other_receiver(&format!("fn case() {{\n{lines}\n}}"), "order", "add")
        };
        for kept in [
            "    order.add(1);\n    order.add(2);",
            "    order.add(1);\n    readd(3);\n    order.address();",
            "    order.add(1);\n    // other.add(2);\n    let s = \"x.add(1)\";",
        ] {
            assert!(!called(kept), "{kept}");
        }
        for refused in [
            "    other.add(1);\n    order.add(1);",
            "    let exp = { let mut o = Order::new(); o.add(4); o };\n    order.add(4);",
            "    Order::add(&mut exp, 4);\n    order.add(4);",
            "    let exp = Order::new().add(4).clone();\n    order.add(4);",
            "    let exp = self.order.add(4);\n    order.add(4);",
            "    let f = Order::add;\n    f(&mut exp, 4);\n    order.add(4);",
            "    exp. add(4);\n    order.add(4);",
            "    Order::new()\n        .add(4);\n    order.add(4);",
        ] {
            assert!(called(refused), "{refused}");
        }
    }

    /// RIPR-SPEC-0228 keyed reads: only an insert at the owner's top level
    /// runs on every call.
    #[test]
    fn unconditional_owner_insert_field_only_at_the_top_level() {
        let owner = "pub fn put(&mut self, sku: &str, qty: u32) {\n    if qty > 100 {\n        self.m.insert(sku.to_string(), 100);\n    } else {\n        self.m.insert(sku.to_string(), qty);\n    }\n    self.m.insert(sku.to_string(), qty);\n    self.items.iter().for_each(|k| self.m.insert(k.clone(), 1));\n    // self.m.insert(sku.to_string(), 0);\n}";
        let runs = |line: usize| unconditional_owner_insert_field(owner, 20, line).is_some();
        assert_eq!(
            unconditional_owner_insert_field(owner, 20, 26).as_deref(),
            Some("m")
        );
        assert!(!runs(22));
        assert!(!runs(24));
        assert!(runs(26));
        assert!(!runs(27));
        assert!(!runs(28));
        assert!(!runs(19));
        assert!(!runs(99));
    }

    /// #8204: a count-only read cannot confirm a map insert the test may
    /// already hold the key for; an empty start or another key still can.
    #[test]
    fn field_collection_count_read_refuses_a_preexisting_key() {
        let owner = OwnerCall::from_symbol("src/shelf.rs::impl Shelf::restock");
        let confirms = |body: &str, assertion_text: &str, line: usize| {
            let test = TestSummary {
                start_line: 1,
                ..test_with_body_assertions(
                    "case",
                    body,
                    vec![OracleFact {
                        line,
                        ..oracle(
                            assertion_text,
                            OracleKind::ExactValue,
                            OracleStrength::Strong,
                        )
                    }],
                )
            };
            field_collection_observer_confirms(
                "stock",
                true,
                false,
                Some(0),
                owner,
                &test,
                &test.assertions[0],
                &|_, _, _| false,
            )
        };
        let seeded = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock.insert(\"A\".to_string(), 1);\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 1);\n}";
        assert!(!confirms(seeded, "assert_eq!(shelf.stock.len(), 1);", 5));
        let empty = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 1);\n}";
        assert!(confirms(empty, "assert_eq!(shelf.stock.len(), 1);", 4));
        let other_key = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock.insert(\"B\".to_string(), 1);\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 2);\n}";
        assert!(confirms(other_key, "assert_eq!(shelf.stock.len(), 2);", 5));
        // A whole-map read of the seeded map still observes the write.
        let whole = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock.insert(\"A\".to_string(), 1);\n    shelf.restock(\"A\", 2);\n    assert_eq!(&shelf.stock[\"A\"], &2);\n}";
        assert!(confirms(whole, "assert_eq!(&shelf.stock[\"A\"], &2);", 5));
        // #8204: an assignment seeding names the key in its own right-hand
        // side; a later statement or a value-side literal cannot demote.
        let assign_seeded = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock = BTreeMap::from([(\"A\", 1)]);\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 1);\n}";
        assert!(!confirms(
            assign_seeded,
            "assert_eq!(shelf.stock.len(), 1);",
            5
        ));
        let later_mention = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock = BTreeMap::new();\n    let label = \"A\";\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 1);\n}";
        assert!(confirms(
            later_mention,
            "assert_eq!(shelf.stock.len(), 1);",
            6
        ));
        let value_side = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock = BTreeMap::from([(\"B\", \"A\")]);\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 2);\n}";
        assert!(confirms(value_side, "assert_eq!(shelf.stock.len(), 2);", 5));
    }

    /// #6640 (spec0231-oracle-events-sent-len-eq): `send(&mut events, 7)`
    /// followed by `assert_eq!(events.len(), 1)` pins the count, not the
    /// pushed id — a `push(id + 1)` mutant passes it. The count read must
    /// confirm only a deleted push, never the payload; payload reads and
    /// wrong-receiver refusals are unchanged.
    #[test]
    fn direct_collection_count_read_confirms_only_call_deletion() {
        let confirms = |count_reads: bool, assertion_text: &str| {
            let test = test_with_body_assertions(
                "send_records_one_event",
                "fn send_records_one_event() {\n    let mut events = Vec::new();\n    send(&mut events, 7);\n}",
                vec![oracle(
                    assertion_text,
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )],
            );
            collection_observer_confirms(
                "events.push(0 + id)",
                count_reads,
                &test,
                &test.assertions[0],
            )
        };
        assert!(!confirms(false, "assert_eq!(events.len(), 1);"));
        assert!(!confirms(false, "assert!(events.is_empty());"));
        assert!(confirms(true, "assert_eq!(events.len(), 1);"));
        assert!(confirms(false, "assert_eq!(events, vec![7]);"));
        assert!(confirms(false, "assert_eq!(events[0], 7);"));
        assert!(confirms(false, "assert_eq!(events.contains(&7), true);"));
        assert!(!confirms(true, "assert_eq!(other.len(), 1);"));
        assert!(!confirms(false, "assert_eq!(other, vec![7]);"));
    }
    /// #7976, RIPR-SPEC-0228 rule 3 for argument-free reads: a call on the
    /// binding between the owner call and the read may rewrite the field,
    /// and a `#[should_panic]` test passes when the values differ.
    #[test]
    fn field_collection_read_refuses_rewrites_and_should_panic() {
        let confirms = |attrs: Vec<String>, lines: &str, assertion_text: &str| {
            let body = format!("fn t() {{\n{lines}\n    {assertion_text}\n}}");
            let line = 2 + lines.lines().count();
            let test = TestSummary {
                start_line: 1,
                attrs: attrs.into(),
                ..test_with_body_assertions(
                    "t",
                    &body,
                    vec![OracleFact {
                        line,
                        ..oracle(
                            assertion_text,
                            OracleKind::ExactValue,
                            OracleStrength::Strong,
                        )
                    }],
                )
            };
            field_collection_observer_confirms(
                "log",
                false,
                true,
                None,
                OwnerCall::from_symbol("src/lib.rs::impl Ob::add"),
                &test,
                &test.assertions[0],
                &|_, getter, field| getter == "entries" && field == "log",
            )
        };
        let read = "assert_eq!(o.entries(), &[4]);";
        let setup = "    let mut o = Ob::new();\n    o.add(4);";
        assert!(confirms(Vec::new(), setup, read));
        // Reads of the collection between the call and the assertion are fine.
        let peek = format!("{setup}\n    let n = o.entries().len();\n    let m = o.log.len();");
        assert!(confirms(Vec::new(), &peek, read));
        for rewrite in [
            "o.reset_to(&[4]);",
            "o.log = vec![4];",
            "o.log.clear();",
            "o.log += 1;",
            "touch(&mut o);",
        ] {
            let lines = format!("{setup}\n    {rewrite}");
            assert!(!confirms(Vec::new(), &lines, read), "{rewrite}");
        }
        for rewrite in [
            "let v = &mut o.log; v.clear(); v.push(4);",
            "write!(o.log, \"x\").unwrap();",
            "(o.log).clear();",
            "(o.log)[0] = 4;",
            "let ref mut v = o.log; v.clear();",
            "o.log <<= 1;",
            "assert!(o.reset_to(&[4]).is_ok()); assert_eq!(1, 1);",
            "std::mem::take(&mut o.log);",
            "o.log[0] = 4;",
            "o.log[0] += 1;",
        ] {
            let lines = format!("{setup}\n    {rewrite}");
            assert!(!confirms(Vec::new(), &lines, read), "{rewrite}");
        }
        // Chained or bound owner results, a write earlier on the read line,
        // and a parenthesized `&mut` borrow (#8866 review).
        for lines in [
            "    let mut o = Ob::new();\n    o.add(4).clear_log();".to_string(),
            "    let mut o = Ob::new();\n    let r = o.add(4);\n    r.log.clear();".to_string(),
            format!("{setup}\n    let r = &mut (o.log); *r = vec![4];"),
        ] {
            assert!(!confirms(Vec::new(), &lines, read), "{lines}");
        }
        assert!(!confirms(
            Vec::new(),
            &format!("{setup}\n    o.reset_to(&[4]);"),
            "assert_eq!(o.entries(), &[4]);"
        ));
        let test = TestSummary {
            start_line: 1,
            ..test_with_body_assertions(
                "t",
                "fn t() {\n    let mut o = Ob::new();\n    o.add(4);\n    o.reset_to(&[4]); assert_eq!(o.entries(), &[4]);\n}",
                Vec::new(),
            )
        };
        assert!(!owner_call_reaches_read_unrewritten(
            &test,
            "o",
            "add",
            4,
            Some("entries"),
            "log",
            Some("Ob"),
        ));
        assert!(confirms(
            Vec::new(),
            "    let mut o = Ob::new();\n    o.add(4).unwrap();",
            read
        ));
        // An owner call on the assertion's own line is never accepted
        // (`owner_calls_before_read` needs an earlier line), so a rewrite
        // between them cannot be credited either (#8866 review).
        let on_line = |middle: &str| {
            let test = TestSummary {
                start_line: 1,
                ..test_with_body_assertions(
                    "t",
                    &format!(
                        "fn t() {{\n    let mut o = Ob::new(); o.add(4); {middle}assert_eq!(o.entries(), &[4]);\n}}"
                    ),
                    Vec::new(),
                )
            };
            owner_call_reaches_read_unrewritten(
                &test,
                "o",
                "add",
                2,
                Some("entries"),
                "log",
                Some("Ob"),
            )
        };
        assert!(!on_line(""));
        assert!(!on_line("o.reset_to(&[4]); "));
        // A second owner call after the rewrite is observed again.
        let again = format!("{setup}\n    o.reset_to(&[]);\n    o.add(4);");
        assert!(confirms(Vec::new(), &again, read));
        assert!(!confirms(vec!["#[should_panic]".to_string()], setup, read));
    }

    /// RIPR-SPEC-0228 keyed reads: a `#[should_panic]` test passes when the
    /// compared values differ, so it never confirms a keyed read.
    #[test]
    fn keyed_field_read_refuses_should_panic_tests() {
        let assertion_text = "assert_eq!(inv.on_hand(\"A\"), 7);";
        let test = TestSummary {
            start_line: 1,
            ..test_with_body_assertions(
                "ships",
                "fn ships() {\n    let mut inv = Inventory::new(2);\n    inv.ship(\"A\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"A\"), 7);\n}",
                vec![OracleFact {
                    line: 4,
                    ..oracle(
                        assertion_text,
                        OracleKind::ExactValue,
                        OracleStrength::Strong,
                    )
                }],
            )
        };
        let admission = ReturnOracleAdmission {
            recording_double_observed: &|_, _| false,
            assertion_has_known_implicit_observer: &|_, _| None,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            primitive_bool_projected_result_identity: &|_, _| false,
            owner_return_pin: &|_, _| false,
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            assertion_admitted: &|_, _| true,
            sibling_exclusion_admitted: &|_, _| true,
            proximity_may_reach_owner: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            owner_parameters: &[],
            expected_reaches_owner: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| true,
            effect_observer_identity: &|_, _| false,
            value_observer_identity: &|_, _| false,
            setter_writes_field: &|_, _, _| false,
            getter_reads_field: &|_, _, _| false,
            collection_argument_observed: &|_, _| false,
            successful_push_call: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_key: &|_, getter, field| {
                (getter == "on_hand" && field == "stock")
                    .then(|| KeyedFallback::Literal("0".to_string()))
            },
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| true,
            call_cannot_store: &|_, _, _, _| Some(EarlierWrite::Reads),
            captured_log_exact_membership_confirms: &|_, _| false,
        };
        let confirms = |test: &TestSummary| {
            keyed_field_read_confirms(
                "stock",
                0,
                OwnerCall::from_symbol("src/inv.rs::impl Inventory::ship"),
                test,
                &test.assertions[0],
                &admission,
            )
        };
        assert!(confirms(&test));
        let panicking = TestSummary {
            attrs: vec!["#[should_panic]".to_string()].into(),
            ..test.clone()
        };
        assert!(!confirms(&panicking));
    }

    /// RIPR-SPEC-0228 keyed reads: the owner call must pass the read key in
    /// the insert key's argument position and must not end on an error path.
    #[test]
    fn owner_call_passes_key_matches_the_key_argument_position() {
        // The body starts at file line 10; the read is its last line.
        let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
        let check = |lines: &str, returns_value: bool, index: usize, key: &str| {
            owner_call_passes_key(
                &body(lines),
                10,
                10 + lines.lines().count(),
                &KeyedCall {
                    binding: "inv",
                    method: "ship",
                    getter: "on_hand",
                    expected: "7",
                    impl_type: "Inventory",
                    returns_value,
                    index,
                    key,
                    path: "stock",
                    // `Inventory::seeded(..)` stands for a constructor that
                    // fills the map.
                    starts_empty: &|impl_type, ctor, field| {
                        impl_type == "Inventory" && field == "stock" && ctor != "seeded"
                    },
                    // `inv.load_defaults()` stands for a method that stores
                    // the expected value; `receive` adds to an entry and
                    // `set` overwrites one.
                    cannot_store: &|impl_type, method, field, expected| {
                        (impl_type == "Inventory"
                            && field == "stock"
                            && expected == "7"
                            && method != "load_defaults")
                            .then_some(match method {
                                "receive" => EarlierWrite::Accumulates,
                                "set" => EarlierWrite::Overwrites,
                                _ => EarlierWrite::Reads,
                            })
                    },
                },
            )
        };
        let passes = |lines: &str, index: usize, key: &str| check(lines, true, index, key);
        let shipped = "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);";
        assert!(passes(shipped, 0, "\"BOLT-M8\""));
        // A `&` on either side is the same key.
        assert!(passes(shipped, 0, "&\"BOLT-M8\""));
        assert!(passes(
            "    let mut inv = Inventory::new(2);\n    let receipt = inv.ship(sku, 3).unwrap();\n    assert_eq!(inv.on_hand(&sku), 7);",
            0,
            "&sku"
        ));
        // A bound result named again before the read may be a `&mut Self`
        // that rewrites the entry.
        for compared in [
            "    assert_eq!(receipt, Receipt { remaining: 7 });\n",
            "    assert_eq!(Receipt { remaining: 7 }, receipt);\n",
        ] {
            assert!(
                passes(
                    &format!(
                        "    let mut inv = Inventory::new(2);\n    let receipt = inv.ship(sku, 3).unwrap();\n{compared}    assert_eq!(inv.on_hand(&sku), 7);"
                    ),
                    0,
                    "&sku"
                ),
                "{compared}"
            );
        }
        for reused in [
            "    let _ = receipt;\n",
            "    receipt.set(sku, 7);\n",
            "    assert_eq!(receipt.set(sku, 7), ());\n",
            "    assert!(touch(receipt));\n",
            "    assert_eq!(x, touch(1, receipt));\n",
            "    assert_reset!(receipt, 7);\n",
            "    assert_eq!(x, touch!(1, receipt));\n",
        ] {
            assert!(!passes(
                &format!(
                    "    let mut inv = Inventory::new(2);\n    let receipt = inv.ship(sku, 3).unwrap();\n{reused}    assert_eq!(inv.on_hand(&sku), 7);"
                ),
                0,
                "&sku"
            ));
        }
        // `?` and `.expect(..)` run the owner to completion; so does a bare
        // call when the owner returns nothing.
        for consumed in [
            "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3)?;\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv = Inventory::new(2);\n    let mut r = inv.ship(\"BOLT-M8\", 3).expect(\"ships\");\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv: Inventory = Default::default();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv = Inventory::default();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        ] {
            assert!(passes(consumed, 0, "\"BOLT-M8\""), "{consumed}");
        }
        let bare = "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3);\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);";
        assert!(check(bare, false, 0, "\"BOLT-M8\""));
        // A bare call to an owner that returns a value may have returned
        // `Err` before the insert.
        assert!(!check(bare, true, 0, "\"BOLT-M8\""));
        // Another key, another position, a key past the argument list.
        assert!(!passes(shipped, 0, "\"NUT-M8\""));
        assert!(!passes(shipped, 1, "\"BOLT-M8\""));
        assert!(!passes(shipped, 2, "\"BOLT-M8\""));
        for refused in [
            // The owner may have returned before the insert.
            "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 30).unwrap_err();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            "    let mut inv = Inventory::new(2);\n    let e = inv.ship(\"BOLT-M8\", 30).expect_err(\"refused\");\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            "    let mut inv = Inventory::new(2);\n    assert!(inv.ship(\"BOLT-M8\", 30).is_err());\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            // A result kept, discarded or projected without being consumed.
            "    let mut inv = Inventory::new(2);\n    let r = inv.ship(\"BOLT-M8\", 30);\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            "    let mut inv = Inventory::new(2);\n    let _ = inv.ship(\"BOLT-M8\", 30).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            "    let mut inv = Inventory::new(2);\n    let ok = inv.ship(\"BOLT-M8\", 30).is_ok();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            "    let mut inv = Inventory::new(2);\n    assert!(!inv.ship(\"BOLT-M8\", 30).is_ok());\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            "    let mut inv = Inventory::new(2);\n    let (a, b) = inv.ship(\"BOLT-M8\", 30).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            // A call that may never run, or no call before the read.
            "    let mut inv = Inventory::new(2);\n    if false { inv.ship(\"BOLT-M8\", 3).unwrap(); }\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
            "    let mut inv = Inventory::new(2);\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);\n    inv.ship(\"BOLT-M8\", 3).unwrap();",
            // A receiver not built as the owner type, or not declared here.
            "    let mut inv = Other::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv = inventory();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv: InventoryView = make();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv = InventoryView::new();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            // A struct literal or an unannotated `Default::default()` is not
            // a constructor verified to leave the map empty.
            "    let mut inv = Inventory { stock: BTreeMap::new() };\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv = Default::default();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv = Inventory::new(2).with(\"BOLT-M8\", 7);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            // A second or nested declaration of the binding.
            "    let mut inv = Inventory::seeded(&[(\"BOLT-M8\", 7)]);\n    { let inv = Inventory::new(2); inv.len(); }\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv = Inventory::seeded(&[(\"BOLT-M8\", 7)]);\n    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    {\n    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);\n    }",
            // An early return before the read, after or before the call.
            "    let mut inv = Inventory::new(2);\n    if skip() { return; }\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    if skip() { return; }\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            // A write on the read's own line, before the assertion.
            "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    inv.set(\"BOLT-M8\", 7); assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        ] {
            assert!(!passes(refused, 0, "\"BOLT-M8\""), "{refused}");
        }
        // A key variable must hold the same value at the call and the read.
        let keyed = |between: &str| {
            format!(
                "    let mut inv = Inventory::new(2);\n    let mut sku = \"A\";\n    inv.ship(sku, 3).unwrap();\n{between}    assert_eq!(inv.on_hand(sku), 7);"
            )
        };
        assert!(passes(&keyed(""), 0, "sku"));
        assert!(passes(&keyed("    let n = 1;\n"), 0, "sku"));
        for between in [
            "    sku = \"B\";\n",
            "    let sku = \"B\";\n",
            "    change(&mut sku);\n",
        ] {
            assert!(!passes(&keyed(between), 0, "sku"), "{between}");
        }
        // Rule 3: between the call and the read the binding may only be
        // read through the getter.
        let rewritten = |between: &str| {
            format!(
                "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n{between}    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);"
            )
        };
        assert!(passes(
            &rewritten("    let before = inv.on_hand(\"BOLT-M8\");\n"),
            0,
            "\"BOLT-M8\""
        ));
        assert!(passes(
            &rewritten("    let invoice = 3;\n"),
            0,
            "\"BOLT-M8\""
        ));
        // A second owner call is itself the accepted call before the read.
        assert!(passes(
            &rewritten("    inv.ship(\"BOLT-M8\", 1).unwrap();\n"),
            0,
            "\"BOLT-M8\""
        ));
        for between in [
            "    inv.set(\"BOLT-M8\", 7);\n",
            "    inv.stock.clear();\n",
            "    reset(&mut inv);\n",
        ] {
            assert!(!passes(&rewritten(between), 0, "\"BOLT-M8\""), "{between}");
        }
        // An earlier statement that already stores the expected value under
        // the key: the read passes whether or not the insert runs.
        let seeded = |before: &str| {
            format!(
                "    let mut inv = Inventory::new(2);\n{before}    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);"
            )
        };
        assert!(passes(
            &seeded("    inv.receive(\"BOLT-M8\", 10);\n"),
            0,
            "\"BOLT-M8\""
        ));
        assert!(passes(
            &seeded("    inv.set(\"NUT-M8\", 1).unwrap();\n    inv.set(\"BOLT-M8\", 10)?;\n"),
            0,
            "\"BOLT-M8\""
        ));
        assert!(passes(
            &seeded("    other.set(\"BOLT-M8\", 7);\n"),
            0,
            "\"BOLT-M8\""
        ));
        // Any earlier call on the binding that could store the expected
        // value: a literal equal to it under any spelling or suffix, a
        // computed or variable argument, a helper taking the binding, or
        // anything that is not a plain call statement.
        for before in [
            "    inv.set(\"BOLT-M8\", 7);\n",
            "    inv.receive(\"BOLT-M8\", 7).unwrap();\n",
            "    inv.receive(\"NUT-M8\", 7);\n",
            "    inv.set(\"BOLT-M8\", 7u32);\n",
            "    inv.set(\"BOLT-M8\", 7_u32);\n",
            "    inv.set(\"BOLT-M8\", 3 + 4);\n",
            "    let v = 7;\n    inv.set(\"BOLT-M8\", v);\n",
            "    seed(&mut inv);\n",
            "    inv.stock.insert(\"BOLT-M8\".into(), 7);\n",
            "    inv.set(\"BOLT-M8\", 10).set(\"BOLT-M8\", 7);\n",
            "    if ready { inv.set(\"BOLT-M8\", 10); }\n",
            "    inv.load_defaults();\n",
            // Two writes where one accumulates can sum to the expected value.
            "    inv.receive(\"BOLT-M8\", 3);\n    inv.receive(\"BOLT-M8\", 4);\n",
            "    inv.set(\"BOLT-M8\", 3);\n    inv.receive(\"BOLT-M8\", 4);\n",
        ] {
            assert!(!passes(&seeded(before), 0, "\"BOLT-M8\""), "{before}");
        }
        assert!(!passes(
            "    let mut inv = Inventory::seeded(&[(\"BOLT-M8\", 7)]);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
            0,
            "\"BOLT-M8\""
        ));
        // A computed key is never matched by spelling alone.
        assert!(!passes(
            "    let mut inv = Inventory::new(2);\n    inv.ship(next(), 3).unwrap();\n    assert_eq!(inv.on_hand(next()), 7);",
            0,
            "next()"
        ));
    }

    #[test]
    fn owner_call_precedes_read_in_crate_admits_only_the_own_crate_literal() {
        // #14407: the receiver of an integration test is built through the
        // owner's own library name. The body starts at file line 10; the read
        // sits on line 13.
        let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
        let precedes = |lines: &str, own_crate: Option<&str>| {
            owner_call_precedes_read_in_crate(
                &body(lines),
                10,
                "c",
                "reset",
                13,
                Some("Counter"),
                own_crate,
            )
        };
        let built =
            "    let mut c = probe::Counter { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);";
        assert!(precedes(built, Some("probe")));
        // Without the established crate name, or under another one, the
        // qualified literal names no known type.
        assert!(!precedes(built, None));
        assert!(!precedes(built, Some("other")));
        for refused in [
            // Another crate's or another type's literal.
            "    let mut c = other::Counter { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);",
            "    let mut c = probe::Gauge { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);",
            // The call is on another binding.
            "    let mut c = probe::Counter { n: 5 };\n    d.reset();\n    assert_eq!(c.n, 1);",
            // Rebound between the call and the read.
            "    let mut c = probe::Counter { n: 5 };\n    c.reset(); let c = probe::Counter { n: 1 };\n    assert_eq!(c.n, 1);",
            // The read comes before the call.
            "    let mut c = probe::Counter { n: 5 };\n    assert_eq!(c.n, 5);\n    c.reset();",
        ] {
            assert!(!precedes(refused, Some("probe")), "{refused}");
        }
        // The unqualified spelling keeps its existing authority either way.
        let plain = "    let mut c = Counter { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);";
        assert!(precedes(plain, None));
    }

    #[test]
    fn owner_call_precedes_read_needs_an_earlier_call_on_the_same_binding() {
        // The body starts at file line 10; the read sits on line 13.
        let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
        let precedes = |lines: &str| {
            owner_call_precedes_read(&body(lines), 10, "order", "add", 13, Some("Order"))
        };
        assert!(precedes(
            "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.entries(), &[4]);"
        ));
        for refused in [
            // Read before the call.
            "    let mut order = Order::new();\n    assert_eq!(order.entries(), &[] as &[u32]);\n    order.add(4);",
            // Rebound between the call and the read.
            "    order.add(4);\n    let order = Order::new();\n    assert!(order.entries().is_empty());",
            "    order.add(4);\n    let mut order = Order::new();\n    assert!(order.entries().is_empty());",
            // A call in a comment or string, or on another binding.
            "    let mut order = Order::new();\n    // order.add(4);\n    assert_eq!(order.entries(), &[] as &[u32]);",
            "    let mut order = Order::new();\n    let s = \"order.add(4)\";\n    assert_eq!(order.entries(), &[] as &[u32]);",
            "    let mut order = Order::new();\n    my_order.add(4);\n    assert_eq!(order.entries(), &[] as &[u32]);",
            // Rebound by a plain assignment, or by a shadow on the call's line.
            "    order.add(4);\n    order = Order::new();\n    assert!(order.entries().is_empty());",
            "    order.add(4); let order = Order::new();\n\n    assert!(order.entries().is_empty());",
            // A call that may never run: in a closure, a branch or a loop.
            "    let later = || order.add(4);\n\n    assert!(order.entries().is_empty());",
            "    if false { order.add(4); }\n\n    assert!(order.entries().is_empty());",
            "    for _ in 0..0 {\n        order.add(4);\n    assert!(order.entries().is_empty());",
        ] {
            assert!(!precedes(refused), "{refused}");
        }
        // A comparison of the binding is not an assignment.
        assert!(precedes(
            "    let mut order = Order::new();\n    order.add(4);\n    let same = order == Order::new();\n    assert_eq!(order.entries(), &[4]);"
        ));
        // Rebinding another name between the call and the read is fine.
        assert!(precedes(
            "    let mut order = Order::new();\n    order.add(4);\n    let orders = Order::new();\n    assert_eq!(order.entries(), &[4]);"
        ));
    }

    /// #7683: a same-named method on another type must not stand in for the
    /// owner's call when crediting a field-collection read.
    #[test]
    fn owner_call_precedes_read_refuses_a_homonym_method_on_another_type() {
        let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
        let precedes = |lines: &str, impl_type: &str| {
            owner_call_precedes_read(&body(lines), 10, "other", "add", 13, Some(impl_type))
        };
        assert!(precedes(
            "    let mut other = Inventory::new();\n    other.add(4);\n    assert_eq!(other.log, vec![4]);",
            "Inventory",
        ));
        for refused in [
            "    let mut other = OtherInventory::default();\n    other.add(4);\n    assert_eq!(other.log, vec![4]);",
            "    let mut other: OtherInventory = Default::default();\n    other.add(4);\n    assert_eq!(other.log, vec![4]);",
            "    // let other = Inventory::new();\n    let mut other = OtherInventory::default();\n    other.add(4);\n    assert_eq!(other.log, vec![4]);",
        ] {
            assert!(!precedes(refused, "Inventory"), "{refused}");
        }
        let confirms = |lines: &str| {
            let test = TestSummary {
                start_line: 10,
                ..test_with_body_assertions(
                    "case",
                    &body(lines),
                    vec![OracleFact {
                        line: 13,
                        ..oracle(
                            "assert_eq!(other.log, vec![4]);",
                            OracleKind::ExactValue,
                            OracleStrength::Strong,
                        )
                    }],
                )
            };
            field_collection_observer_confirms(
                "log",
                false,
                true,
                None,
                OwnerCall::from_symbol("src/lib.rs::impl Inventory::add"),
                &test,
                &test.assertions[0],
                &|_, _, _| true,
            )
        };
        assert!(!confirms(
            "    let mut other = OtherInventory::default();\n    other.add(4);"
        ));
        assert!(confirms(
            "    let mut other = Inventory::new();\n    other.add(4);"
        ));
    }
    use std::path::PathBuf;

    fn related(name: &str, line: usize, reason: Option<RelationReason>) -> RelatedTest {
        RelatedTest {
            name: name.to_string(),
            file: PathBuf::from("tests/lib.rs"),
            line,
            oracle: Some(format!("assert_eq!({name}, 1);")),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: reason,
            relation_confidence: reason.map(RelationReason::confidence),
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }
    }

    fn smoke_row(name: &str, line: usize, text: &str) -> RelatedTest {
        RelatedTest {
            oracle: Some(text.to_string()),
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Smoke,
            ..related(name, line, Some(RelationReason::DirectOwnerCall))
        }
    }

    #[test]
    fn complete_proximity_scope_rejects_a_hidden_direct_or_refused_oracle() {
        let mut direct = related("snapshot", 1, Some(RelationReason::DirectOwnerCall));
        direct.oracle = None;
        direct.miss = Some(RelatedTestMiss::NoAssertion);
        let mut rows = vec![direct.clone()];
        rows.extend((0..12).map(|n| {
            related(
                &format!("sibling{n}"),
                n + 2,
                Some(RelationReason::SameTestFile),
            )
        }));
        assert!(super::only_proximity_oracles(&rows));
        for hidden in [
            related("hidden", 100, Some(RelationReason::DirectOwnerCall)),
            RelatedTest {
                name: "refused".to_string(),
                miss: Some(RelatedTestMiss::AssertionNotCredited),
                ..direct.clone()
            },
            related("unknown_relation", 101, None),
        ] {
            let mut control = rows.clone();
            control.push(hidden);
            assert!(!super::only_proximity_oracles(&control));
        }
    }

    fn oracle_texts(rows: &[RelatedTest]) -> Vec<(&str, &str)> {
        rows.iter()
            .map(|row| (row.name.as_str(), row.oracle.as_deref().unwrap_or("")))
            .collect()
    }

    /// #8386: `let v = f().unwrap(); assert_eq!(v, ..)` is one test; the
    /// setup statement must not appear as a second, "smoke only" row.
    #[test]
    fn setup_unwrap_row_is_dropped_beside_the_same_tests_assertion() {
        let (finalized, total) = finalize_related_tests(
            vec![
                smoke_row("parses_small", 3, "parse(\"5\").unwrap();"),
                RelatedTest {
                    oracle: Some("assert_eq!(v, 5);".to_string()),
                    ..related("parses_small", 3, Some(RelationReason::DirectOwnerCall))
                },
                smoke_row("setup_expect", 9, "parse(\"5\").expect(\"parses\");"),
                RelatedTest {
                    oracle: Some("assert!(v.is_ok());".to_string()),
                    oracle_kind: OracleKind::SmokeOnly,
                    oracle_strength: OracleStrength::Smoke,
                    ..related("setup_expect", 9, Some(RelationReason::DirectOwnerCall))
                },
            ],
            None,
        );
        assert_eq!(
            oracle_texts(&finalized),
            vec![
                ("parses_small", "assert_eq!(v, 5);"),
                ("setup_expect", "assert!(v.is_ok());")
            ]
        );
        assert_eq!(total, 2);
    }

    /// #9122: a multi-line builder chain ending in `.unwrap()` is the same
    /// setup statement as the one-line form, so it is dropped beside the
    /// test's real `assert_eq!` rather than graded "smoke only".
    #[test]
    fn multiline_builder_chain_setup_row_is_dropped_beside_the_assertion() {
        let chain = "Dfa::builder()\n            .configure(true)\n            .build(\"a+\")\n            .unwrap();";
        let (finalized, total) = finalize_related_tests(
            vec![
                smoke_row("builder_test", 3, chain),
                RelatedTest {
                    oracle: Some("assert_eq!(expected, dfa.try_search_fwd(&input));".to_string()),
                    ..related("builder_test", 3, Some(RelationReason::DirectOwnerCall))
                },
            ],
            None,
        );
        assert_eq!(
            oracle_texts(&finalized),
            vec![(
                "builder_test",
                "assert_eq!(expected, dfa.try_search_fwd(&input));"
            )]
        );
        assert_eq!(total, 1);
    }

    /// Discriminating negatives for #9122: a multi-line chain stays a row when
    /// it is the test's only oracle, when it does not end in unwrap/expect,
    /// when a continuation line carries an assertion, or when the lines are
    /// separate statements rather than one method chain.
    #[test]
    fn multiline_setup_row_stays_unless_it_is_a_bare_unwrap_chain_beside_an_assertion() {
        let real = |name: &str, line: usize| RelatedTest {
            oracle: Some("assert_eq!(v, 5);".to_string()),
            ..related(name, line, Some(RelationReason::DirectOwnerCall))
        };
        let rows = vec![
            smoke_row(
                "only_chain",
                3,
                "Dfa::builder()\n    .build(\"a\")\n    .unwrap();",
            ),
            smoke_row(
                "not_unwrap",
                10,
                "Dfa::builder()\n    .build(\"a\")\n    .len();",
            ),
            real("not_unwrap", 10),
            smoke_row(
                "asserting",
                20,
                "Dfa::builder()\n    .inspect(|d| assert!(d.ok()))\n    .unwrap();",
            ),
            real("asserting", 20),
            smoke_row("two_statements", 30, "setup();\n    build().unwrap();"),
            real("two_statements", 30),
        ];
        let (finalized, total) = finalize_related_tests(rows, None);
        assert_eq!(total, 7);
        let names: Vec<(&str, bool)> = finalized
            .iter()
            .map(|row| {
                (
                    row.name.as_str(),
                    row.oracle.as_deref() == Some("assert_eq!(v, 5);"),
                )
            })
            .collect();
        for name in ["only_chain", "not_unwrap", "asserting", "two_statements"] {
            let smoke_kept = finalized
                .iter()
                .any(|row| row.name == name && row.oracle.as_deref() != Some("assert_eq!(v, 5);"));
            assert!(smoke_kept, "{name} smoke row must stay: {names:?}");
        }
    }

    /// The drop is conditional: a test whose only oracle is the unwrap, a
    /// same-named test elsewhere, a real smoke assertion and a chained call
    /// all stay listed.
    #[test]
    fn setup_unwrap_row_stays_when_it_is_the_tests_only_oracle() {
        let (finalized, total) = finalize_related_tests(
            vec![
                smoke_row("only_unwrap", 3, "parse(\"5\").unwrap();"),
                smoke_row("other_test", 20, "parse(\"5\").unwrap();"),
                RelatedTest {
                    file: PathBuf::from("tests/other.rs"),
                    oracle: Some("assert_eq!(v, 5);".to_string()),
                    ..related("other_test", 20, Some(RelationReason::DirectOwnerCall))
                },
                smoke_row("chained", 30, "parse(\"5\").unwrap().len();"),
                smoke_row(
                    "chained",
                    30,
                    "parse(\"5\").expect(\"a\").expect(\"b\").len();",
                ),
                smoke_row("real_smoke", 40, "assert!(parse(\"5\").is_ok());"),
                smoke_row("real_smoke", 40, "parse(\"5\").unwrap();"),
            ],
            None,
        );
        assert_eq!(total, 6);
        let mut got: Vec<(String, String, String)> = finalized
            .iter()
            .map(|row| {
                (
                    row.name.clone(),
                    row.file.display().to_string(),
                    row.oracle.clone().unwrap_or_default(),
                )
            })
            .collect();
        got.sort();
        let row = |n: &str, f: &str, o: &str| (n.to_string(), f.to_string(), o.to_string());
        let mut want = vec![
            row("only_unwrap", "tests/lib.rs", "parse(\"5\").unwrap();"),
            row("other_test", "tests/lib.rs", "parse(\"5\").unwrap();"),
            row("other_test", "tests/other.rs", "assert_eq!(v, 5);"),
            row("chained", "tests/lib.rs", "parse(\"5\").unwrap().len();"),
            row(
                "chained",
                "tests/lib.rs",
                "parse(\"5\").expect(\"a\").expect(\"b\").len();",
            ),
            row(
                "real_smoke",
                "tests/lib.rs",
                "assert!(parse(\"5\").is_ok());",
            ),
        ];
        want.sort();
        assert_eq!(got, want);
    }

    /// Renderers show the first related test as the primary one, so the
    /// finalized order must lead with the strongest relation rather than
    /// the alphabetically first name.
    #[test]
    fn finalized_related_tests_lead_with_the_strongest_relation() {
        let (finalized, _) = finalize_related_tests(
            vec![
                related(
                    "a_same_file_neighbor",
                    3,
                    Some(RelationReason::SameTestFile),
                ),
                related("b_unknown_origin", 5, None),
                related(
                    "c_direct_owner_call",
                    9,
                    Some(RelationReason::DirectOwnerCall),
                ),
                related(
                    "c_direct_owner_call",
                    9,
                    Some(RelationReason::DirectOwnerCall),
                ),
                related(
                    "d_direct_owner_call",
                    1,
                    Some(RelationReason::DirectOwnerCall),
                ),
            ],
            None,
        );
        let names: Vec<&str> = finalized.iter().map(|test| test.name.as_str()).collect();
        let ranks: Vec<u8> = finalized.iter().map(related_test_rank).collect();
        let mut descending = ranks.clone();
        descending.sort_by(|a, b| b.cmp(a));
        assert_eq!(ranks, descending, "ranks must not increase: {names:?}");
        assert_eq!(names.first(), Some(&"c_direct_owner_call"));
        assert_eq!(names.last(), Some(&"b_unknown_origin"));
        assert_eq!(names.len(), 4, "duplicate entries still dedup: {names:?}");
    }

    /// #8387: a test the diff adds or changes leads its confidence tier and
    /// survives the render cap, but is never lifted above a higher tier.
    #[test]
    fn finalized_related_tests_lead_with_diff_touched_tests_within_a_tier() {
        let mut input: Vec<_> = (0..10)
            .map(|index| {
                related(
                    &format!("case_{index:02}"),
                    10 + index,
                    Some(RelationReason::WeakTokenSubstring),
                )
            })
            .collect();
        input.push(related(
            "strong_direct_call",
            1,
            Some(RelationReason::DirectOwnerCall),
        ));
        let files = [crate::analysis::diff::ChangedFile {
            path: input[9].file.clone(),
            added_lines: vec![crate::analysis::diff::ChangedLine {
                line: 19,
                text: String::new(),
                new_side_line: 19,
            }],
            removed_lines: Vec::new(),
        }];
        let tests = [TestSummary {
            name: "case_09".to_string(),
            file: input[9].file.clone(),
            start_line: 19,
            end_line: 25,
            body: Default::default(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }];
        let touched =
            crate::analysis::classify::DiffTouchedTests::from_changed_files(&files, &tests);
        assert!(
            touched.touches(&input[9].file, 19),
            "setup: case_09 touched"
        );

        let (plain, _) = finalize_related_tests(input.clone(), None);
        assert!(
            plain.iter().all(|test| test.name != "case_09"),
            "setup: without the diff signal the cap drops case_09: {plain:?}"
        );

        let (ranked, total) = finalize_related_tests(input, Some(&touched));
        let names: Vec<&str> = ranked.iter().map(|test| test.name.as_str()).collect();
        assert_eq!(total, 11);
        assert_eq!(names[0], "strong_direct_call", "a higher tier still leads");
        assert_eq!(names[1], "case_09", "the touched test leads its tier");
    }

    fn nine_file_location_rows_and_one_demoted_row() -> Vec<RelatedTest> {
        let mut input: Vec<_> = (0..9)
            .map(|index| RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    &format!("doc_{index:02}"),
                    10 + index,
                    Some(RelationReason::SameTestFile),
                )
            })
            .collect();
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                "truncate_to_zero",
                40,
                Some(RelationReason::WeakTokenSubstring),
            )
        });
        input
    }

    fn owner_call_rows(lines: &[usize]) -> std::collections::BTreeSet<OwnerCallKey> {
        lines
            .iter()
            .map(|line| {
                (
                    PathBuf::from("tests/lib.rs"),
                    *line,
                    "truncate_to_zero".to_string(),
                )
            })
            .collect()
    }

    /// #9175: a demoted row whose test calls the owner replaces a trailing
    /// file-location-only row in the capped window, keeps its disclosure, and
    /// never becomes the primary (first) row.
    #[test]
    fn owner_calling_demoted_row_is_retained_over_file_location_rows_but_never_first() {
        let input = nine_file_location_rows_and_one_demoted_row();
        let (plain, _) = finalize_related_tests(input.clone(), None);
        assert!(
            plain.iter().all(|test| test.name != "truncate_to_zero"),
            "setup: without the owner-call signal the cap drops the demoted row: {plain:?}"
        );

        let calls = owner_call_rows(&[40]);
        let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!(total, 10);
        assert_eq!(kept.len(), RELATED_TESTS_RENDER_CAP);
        assert_eq!(kept[0], plain[0], "the primary row is unchanged");
        assert_eq!(kept[1].name, "truncate_to_zero");
        assert_eq!(
            kept[1].relation_reason,
            Some(RelationReason::WeakTokenSubstring)
        );
        assert_eq!(kept[1].relation_confidence, Some(RelationConfidence::Low));
        assert_eq!(kept[1].miss, Some(RelatedTestMiss::NoCallPath));
        assert_eq!(&kept[2..], &plain[1..plain.len() - 1], "no other row moves");
    }

    /// #9175 negative and order pin: an unsignalled demoted row stays
    /// dropped; with the signal, higher tiers and other medium relations
    /// (here `AssertionTargetAffinity`) keep their positions, the lifted row
    /// goes after the last of them and before the remaining file-location
    /// rows, and only the trailing file-location row is displaced.
    #[test]
    fn owner_call_signal_keeps_other_relations_in_place() {
        let mut input = nine_file_location_rows_and_one_demoted_row();
        input.push(related("direct", 1, Some(RelationReason::DirectOwnerCall)));
        input.push(related(
            "affinity",
            2,
            Some(RelationReason::AssertionTargetAffinity),
        ));
        let (plain, _) = finalize_related_tests(input.clone(), None);
        let calls = owner_call_rows(&[99]);
        let (ranked, _) = finalize_related_tests_with_owner_calls(input.clone(), None, &calls);
        assert_eq!(ranked, plain, "an unsignalled demoted row changes nothing");

        let calls = owner_call_rows(&[40]);
        let (ranked, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
        let names: Vec<&str> = ranked.iter().map(|test| test.name.as_str()).collect();
        assert_eq!(total, 12);
        assert_eq!(
            names,
            [
                "direct",
                "affinity",
                "truncate_to_zero",
                "doc_00",
                "doc_01",
                "doc_02",
                "doc_03",
                "doc_04"
            ]
        );
    }

    /// #9175 order pin: with a medium non-location row at the window tail the
    /// last location-only row is displaced, the tail row shifts up, and the
    /// lifted row lands ahead of every surviving location-only row (not
    /// behind the tail row). Row 0 is unchanged.
    #[test]
    fn owner_call_signal_shifts_a_tail_medium_row_up_one_place() {
        let mut input: Vec<_> = (0..6)
            .map(|index| RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    &format!("doc_{index:02}"),
                    10 + index,
                    Some(RelationReason::SameTestFile),
                )
            })
            .collect();
        input.push(related("direct", 1, Some(RelationReason::DirectOwnerCall)));
        input.push(related(
            "zzz_affinity",
            2,
            Some(RelationReason::AssertionTargetAffinity),
        ));
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                "truncate_to_zero",
                40,
                Some(RelationReason::WeakTokenSubstring),
            )
        });
        let names = |rows: &[RelatedTest]| -> Vec<String> {
            rows.iter().map(|test| test.name.clone()).collect()
        };
        let (plain, _) = finalize_related_tests(input.clone(), None);
        assert_eq!(
            names(&plain),
            [
                "direct",
                "doc_00",
                "doc_01",
                "doc_02",
                "doc_03",
                "doc_04",
                "doc_05",
                "zzz_affinity"
            ]
        );
        let calls = owner_call_rows(&[40]);
        let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!(total, 9);
        assert_eq!(
            names(&kept),
            [
                "direct",
                "truncate_to_zero",
                "doc_00",
                "doc_01",
                "doc_02",
                "doc_03",
                "doc_04",
                "zzz_affinity"
            ]
        );
    }

    /// #9175: rows are keyed by file, start line and name, so an unsignalled
    /// demoted test sharing a start line with a signalled one is not lifted.
    #[test]
    fn owner_call_signal_does_not_lift_a_sibling_sharing_a_start_line() {
        let mut input = nine_file_location_rows_and_one_demoted_row();
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                "sibling_same_line",
                40,
                Some(RelationReason::WeakTokenSubstring),
            )
        });
        let calls = owner_call_rows(&[40]);
        let (kept, _) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert!(kept.iter().any(|test| test.name == "truncate_to_zero"));
        assert!(kept.iter().all(|test| test.name != "sibling_same_line"));
    }

    /// #9175 regression: extra assertions of one absent demoted test must
    /// not evict distinct tests; the test is retained once.
    #[test]
    fn owner_call_signal_admits_one_row_per_absent_test() {
        let mut input = nine_file_location_rows_and_one_demoted_row();
        for index in 0..8 {
            input.push(RelatedTest {
                oracle: Some(format!("assert_eq!(extra_{index}, 1);")),
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    "truncate_to_zero",
                    40,
                    Some(RelationReason::WeakTokenSubstring),
                )
            });
        }
        let calls = owner_call_rows(&[40]);
        let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!(total, 18);
        assert_eq!(kept.len(), RELATED_TESTS_RENDER_CAP);
        assert_eq!(
            kept.iter()
                .filter(|test| test.name == "truncate_to_zero")
                .count(),
            1
        );
        assert_ne!(kept[0].name, "truncate_to_zero");
        assert_eq!(
            kept.iter()
                .filter(|test| test.name.starts_with("doc_"))
                .count(),
            7
        );
    }

    /// #9175 regression: a demoted test already in the window behind
    /// location-only rows moves up without gaining rows or evicting others.
    #[test]
    fn owner_call_signal_repositions_a_test_already_in_the_window_without_extra_rows() {
        let mut input: Vec<_> = (0..7)
            .map(|index| RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    &format!("doc_{index:02}"),
                    10 + index,
                    Some(RelationReason::SameTestFile),
                )
            })
            .collect();
        for oracle in [
            "assert_eq!(a, 1);",
            "assert_eq!(b, 2);",
            "assert_eq!(c, 3);",
        ] {
            input.push(RelatedTest {
                oracle: Some(oracle.to_string()),
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    "truncate_to_zero",
                    40,
                    Some(RelationReason::WeakTokenSubstring),
                )
            });
        }
        let (plain, plain_total) = finalize_related_tests(input.clone(), None);
        let plain_index = plain
            .iter()
            .position(|test| test.name == "truncate_to_zero");
        assert_eq!(
            plain_index,
            Some(7),
            "setup: the demoted test is already in the window, behind seven location-only rows"
        );
        let calls = owner_call_rows(&[40]);
        let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!((kept.len(), total), (plain.len(), plain_total));
        assert_eq!(kept[0], plain[0], "row 0 is unchanged");
        assert_eq!(kept[1].name, "truncate_to_zero", "moved ahead of the docs");
        let mut kept_rows = kept.clone();
        let mut plain_rows = plain;
        kept_rows.sort_by(|a, b| (&a.name, &a.oracle).cmp(&(&b.name, &b.oracle)));
        plain_rows.sort_by(|a, b| (&a.name, &a.oracle).cmp(&(&b.name, &b.oracle)));
        assert_eq!(kept_rows, plain_rows, "no row added, evicted or changed");
    }

    /// #9175 regression: several distinct signalled tests already in the
    /// window behind location-only rows (one at the last index) move up
    /// together, in their original relative order, without panicking or
    /// changing the multiset of rows.
    #[test]
    fn owner_call_signal_repositions_several_windowed_tests_in_order() {
        let mut input: Vec<_> = (0..6)
            .map(|index| RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    &format!("doc_{index:02}"),
                    10 + index,
                    Some(RelationReason::SameTestFile),
                )
            })
            .collect();
        for (name, line) in [("demoted_a", 40), ("demoted_b", 41)] {
            input.push(RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(name, line, Some(RelationReason::WeakTokenSubstring))
            });
        }
        for (name, line) in [("zz_extra_a", 90), ("zz_extra_b", 91)] {
            input.push(RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(name, line, Some(RelationReason::WeakTokenSubstring))
            });
        }
        let (plain, plain_total) = finalize_related_tests(input.clone(), None);
        let names = |rows: &[RelatedTest]| -> Vec<String> {
            rows.iter().map(|test| test.name.clone()).collect()
        };
        assert_eq!(
            names(&plain),
            [
                "doc_00",
                "doc_01",
                "doc_02",
                "doc_03",
                "doc_04",
                "doc_05",
                "demoted_a",
                "demoted_b"
            ],
            "setup: both signalled tests sit behind the location rows, one at the last index"
        );
        let calls: std::collections::BTreeSet<OwnerCallKey> = [
            (PathBuf::from("tests/lib.rs"), 40, "demoted_a".to_string()),
            (PathBuf::from("tests/lib.rs"), 41, "demoted_b".to_string()),
        ]
        .into_iter()
        .collect();
        let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!((kept.len(), total), (plain.len(), plain_total));
        assert_eq!(
            names(&kept),
            [
                "doc_00",
                "demoted_a",
                "demoted_b",
                "doc_01",
                "doc_02",
                "doc_03",
                "doc_04",
                "doc_05"
            ]
        );
        let mut kept_rows = kept;
        let mut plain_rows = plain;
        kept_rows.sort_by(|a, b| a.name.cmp(&b.name));
        plain_rows.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(kept_rows, plain_rows, "no row added, evicted or changed");
    }

    /// #9175 regression: non-adjacent signalled tests (an unsignalled demoted
    /// row between them) move up without moving the unsignalled row.
    #[test]
    fn owner_call_signal_repositions_non_adjacent_windowed_tests() {
        let mut input: Vec<_> = (0..5)
            .map(|index| RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    &format!("doc_{index:02}"),
                    10 + index,
                    Some(RelationReason::SameTestFile),
                )
            })
            .collect();
        for (name, line) in [
            ("demoted_a", 40),
            ("demoted_b_plain", 41),
            ("demoted_c", 42),
        ] {
            input.push(RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(name, line, Some(RelationReason::WeakTokenSubstring))
            });
        }
        for (name, line) in [("zz_extra_a", 90), ("zz_extra_b", 91)] {
            input.push(RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(name, line, Some(RelationReason::WeakTokenSubstring))
            });
        }
        let (plain, plain_total) = finalize_related_tests(input.clone(), None);
        let calls: std::collections::BTreeSet<OwnerCallKey> = [
            (PathBuf::from("tests/lib.rs"), 40, "demoted_a".to_string()),
            (PathBuf::from("tests/lib.rs"), 42, "demoted_c".to_string()),
        ]
        .into_iter()
        .collect();
        let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!((kept.len(), total), (plain.len(), plain_total));
        let names: Vec<&str> = kept.iter().map(|test| test.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "doc_00",
                "demoted_a",
                "demoted_c",
                "doc_01",
                "doc_02",
                "doc_03",
                "doc_04",
                "demoted_b_plain"
            ]
        );
    }

    /// #9175 control: distinct signalled tests that tie are each retained,
    /// one row apiece, up to the number of displaceable rows.
    #[test]
    fn owner_call_signal_retains_distinct_tied_tests() {
        let mut input = nine_file_location_rows_and_one_demoted_row();
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                "second_demoted",
                41,
                Some(RelationReason::WeakTokenSubstring),
            )
        });
        let calls: std::collections::BTreeSet<OwnerCallKey> = [
            (
                PathBuf::from("tests/lib.rs"),
                40,
                "truncate_to_zero".to_string(),
            ),
            (
                PathBuf::from("tests/lib.rs"),
                41,
                "second_demoted".to_string(),
            ),
        ]
        .into_iter()
        .collect();
        let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!(total, 11);
        assert_eq!(kept.len(), RELATED_TESTS_RENDER_CAP);
        assert_ne!(kept[0].name, "truncate_to_zero");
        for name in ["truncate_to_zero", "second_demoted"] {
            assert_eq!(kept.iter().filter(|test| test.name == name).count(), 1);
        }
    }

    /// #9175 control: an unmatched demoted row (`assertion_not_observing`)
    /// is packed only into free slots, so the signal never retains it.
    #[test]
    fn owner_call_signal_never_retains_an_unmatched_row() {
        let mut input: Vec<_> = (0..9)
            .map(|index| RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    &format!("doc_{index:02}"),
                    10 + index,
                    Some(RelationReason::SameTestFile),
                )
            })
            .collect();
        input.push(RelatedTest {
            oracle: None,
            miss: Some(RelatedTestMiss::AssertionNotObserving),
            miss_support: None,
            role: RelatedTestRole::ExaminedOnly,
            ..related(
                "truncate_to_zero",
                40,
                Some(RelationReason::WeakTokenSubstring),
            )
        });
        let (plain, _) = finalize_related_tests(input.clone(), None);
        let calls = owner_call_rows(&[40]);
        let (kept, _) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!(kept, plain);
        assert!(kept.iter().all(|test| test.name != "truncate_to_zero"));
    }

    /// #9175 negative: with no file-location row to displace, nothing moves.
    #[test]
    fn owner_call_signal_displaces_nothing_without_file_location_rows() {
        let mut input: Vec<_> = (0..9)
            .map(|index| {
                related(
                    &format!("direct_{index}"),
                    index + 1,
                    Some(RelationReason::DirectOwnerCall),
                )
            })
            .collect();
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                "truncate_to_zero",
                40,
                Some(RelationReason::WeakTokenSubstring),
            )
        });
        let (plain, _) = finalize_related_tests(input.clone(), None);
        let calls = owner_call_rows(&[40]);
        let (kept, _) = finalize_related_tests_with_owner_calls(input, None, &calls);
        assert_eq!(kept, plain);
    }

    /// #9175: only a captured call to the owner's bare name on a demoted
    /// relation raises the signal.
    #[test]
    fn owner_call_signal_needs_a_captured_owner_call_on_a_demoted_relation() {
        let call = |name: &str| crate::analysis::rust_index::CallFact {
            line: 1,
            name: name.to_string(),
            text: format!("x.{name}(0)").into(),
        };
        let test = |name: &str, line: usize, calls: Vec<_>| TestSummary {
            name: name.to_string(),
            file: PathBuf::from("tests/lib.rs"),
            start_line: line,
            end_line: line + 3,
            body: Default::default(),
            calls: calls.into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };
        let calling = test("calls_owner", 1, vec![call("truncate")]);
        let other_call = test("calls_other", 5, vec![call("clear")]);
        let direct = test("direct", 9, vec![call("truncate")]);
        let mut probe = probe(ProbeFamily::Predicate, "len == 0");
        probe.owner = Some(SymbolId("src/bytes.rs::impl Bytes::truncate".to_string()));
        let related_tests = [
            (&calling, RelationReason::WeakTokenSubstring),
            (&other_call, RelationReason::WeakTokenSubstring),
            (&direct, RelationReason::DirectOwnerCall),
        ];
        assert_eq!(
            owner_call_demoted_rows(&probe, &related_tests),
            std::collections::BTreeSet::from([(
                PathBuf::from("tests/lib.rs"),
                1,
                "calls_owner".to_string()
            )])
        );
        probe.owner = None;
        assert!(owner_call_demoted_rows(&probe, &related_tests).is_empty());
    }

    /// #15026: a row is near the owner when its test calls the owner or a
    /// name the caller walk says reaches it; a test calling neither is not.
    #[test]
    fn near_owner_rows_name_tests_that_call_the_owner_or_its_caller() {
        let call = |name: &str| crate::analysis::rust_index::CallFact {
            line: 1,
            name: name.to_string(),
            text: format!("{name}(\"\", \"\")").into(),
        };
        let test = |name: &str, line: usize, calls: Vec<_>| TestSummary {
            name: name.to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: line,
            end_line: line + 3,
            body: Default::default(),
            calls: calls.into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };
        let wrapper = test("jaro_both_empty", 10, vec![call("jaro")]);
        let direct = test("generic_jaro_diff", 20, vec![call("generic_jaro")]);
        let unrelated = test("bigrams_iterator", 30, vec![call("bigrams")]);
        let mut probe = probe(ProbeFamily::Predicate, "min_bound < j");
        probe.owner = Some(SymbolId("src/lib.rs::generic_jaro".to_string()));
        let related_tests = [
            (&wrapper, RelationReason::SameTestFile),
            (&direct, RelationReason::DirectOwnerCall),
            (&unrelated, RelationReason::SameTestFile),
        ];
        let calls_jaro = |test: &TestSummary| test.calls.iter().any(|call| call.name == "jaro");
        let key = |name: &str, line: usize| (PathBuf::from("src/lib.rs"), line, name.to_string());
        assert_eq!(
            near_owner_rows(&probe, &related_tests, &calls_jaro),
            std::collections::BTreeSet::from([
                key("jaro_both_empty", 10),
                key("generic_jaro_diff", 20)
            ])
        );
        assert_eq!(
            near_owner_rows(&probe, &related_tests, &|_| false),
            std::collections::BTreeSet::from([key("generic_jaro_diff", 20)]),
            "without a reaching caller only the direct call is near"
        );
    }

    /// #15026: within one tier, a row near the owner fills the window ahead
    /// of name order, while a higher tier still leads and the total stays.
    #[test]
    fn finalized_related_tests_lead_with_rows_near_the_owner_within_a_tier() {
        let mut input: Vec<_> = (0..10)
            .map(|index| RelatedTest {
                miss: Some(RelatedTestMiss::NoCallPath),
                miss_support: None,
                ..related(
                    &format!("case_{index:02}"),
                    10 + index,
                    Some(RelationReason::SameTestFile),
                )
            })
            .collect();
        input.push(related(
            "strong_direct_call",
            1,
            Some(RelationReason::DirectOwnerCall),
        ));
        let near_key = (input[9].file.clone(), input[9].line, input[9].name.clone());

        let (plain, _) = finalize_related_tests(input.clone(), None);
        assert!(
            plain.iter().all(|test| test.name != "case_09"),
            "setup: in name order the cap drops case_09: {plain:?}"
        );

        let (ranked, total, _) = finalize_related_tests_with_direct_rows(
            input,
            None,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::from([near_key]),
        );
        let names: Vec<&str> = ranked.iter().map(|test| test.name.as_str()).collect();
        assert_eq!(total, 11);
        assert_eq!(names[0], "strong_direct_call", "a higher tier still leads");
        assert_eq!(names[1], "case_09", "the near row leads its tier");
        assert_eq!(names[2], "case_00", "name order holds after it");
    }

    #[test]
    fn related_test_total_retains_six_eight_nine_matches_without_changing_packed_prefix() {
        for count in [6, 8, 9] {
            let input: Vec<_> = (0..count)
                .map(|index| {
                    related(
                        &format!("case_{index:02}"),
                        index + 1,
                        Some(RelationReason::DirectOwnerCall),
                    )
                })
                .collect();
            let (packed, total) = finalize_related_tests(input.clone(), None);
            assert_eq!(total, count);
            assert_eq!(packed.len(), count.min(RELATED_TESTS_RENDER_CAP));
            let previous_prefix = if count > RELATED_TESTS_RENDER_CAP {
                pack_unique_tests_first(input, RELATED_TESTS_RENDER_CAP)
            } else {
                input
            };
            assert_eq!(packed, previous_prefix);
        }
    }

    #[test]
    fn related_test_total_uses_existing_post_dedup_oracle_row_unit() {
        let mut input: Vec<_> = (0..9)
            .map(|index| {
                related(
                    &format!("case_{index:02}"),
                    index + 1,
                    Some(RelationReason::DirectOwnerCall),
                )
            })
            .collect();
        let first = related("case_00", 1, Some(RelationReason::DirectOwnerCall));
        input.push(first.clone()); // Existing name/oracle dedup removes this.
        let mut second_oracle = first;
        second_oracle.oracle = Some("assert_eq!(different_observer, 2);".to_string());
        input.push(second_oracle); // A distinct oracle row remains the count unit.
        let (packed, total) = finalize_related_tests(input, None);
        assert_eq!(total, 10);
        assert_eq!(packed.len(), 8);
        assert_eq!(
            packed
                .iter()
                .map(|test| test.name.as_str())
                .collect::<Vec<_>>(),
            (0..8)
                .map(|index| format!("case_{index:02}"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn strongest_oracle_cannot_borrow_weaker_assertion_confirmation() -> Result<(), String> {
        for family in [ProbeFamily::ReturnValue, ProbeFamily::CallDeletion] {
            let probe = probe(family, "compute_score(input)");
            let exact = oracle(
                "assert_eq!(unrelated, 42);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            );
            let weak = oracle(
                "assert!(compute_score > 0);",
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
            );
            for assertions in [
                vec![exact.clone(), weak.clone()],
                vec![weak.clone(), exact.clone()],
            ] {
                let test = test_with_assertions("mixed_oracles", assertions);
                let (_, discriminate, _) =
                    reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
                if discriminate.state != StageState::Weak {
                    return Err(format!(
                        "unrelated exact oracle borrowed weak confirmation: {discriminate:?}"
                    ));
                }
            }
            let strong_test = test_with_assertions("unrelated_exact", vec![exact]);
            let weak_test = test_with_assertions("weak_owner_observer", vec![weak]);
            for related in [
                vec![
                    (&strong_test, RelationReason::SameTestFile),
                    (&weak_test, RelationReason::DirectOwnerCall),
                ],
                vec![
                    (&weak_test, RelationReason::DirectOwnerCall),
                    (&strong_test, RelationReason::SameTestFile),
                ],
            ] {
                let (_, discriminate, _) = reveal_evidence(&probe, &related);
                if discriminate.state != StageState::Weak {
                    return Err(format!(
                        "unrelated test supplied exact discrimination: {discriminate:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    /// A changed `?` propagation is visible only as an error. A success-value
    /// assertion that shares the reader's name (ripgrep `line_buffer.rs`
    /// `rdr.read(..)?` vs a test's `rdr.bstr()`) must not confirm it; an
    /// error-observing assertion over the same name still does.
    #[test]
    fn error_path_is_confirmed_only_by_an_error_observing_assertion() -> Result<(), String> {
        let probe = probe(ProbeFamily::ErrorPath, "let n = rdr.read(&mut buf)?;");
        let success = test_with_assertions(
            "reads_everything",
            vec![oracle(
                "assert_eq!(rdr.len(), 10);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&success, RelationReason::DirectOwnerCall)]);
        if discriminate.state != StageState::Weak {
            return Err(format!(
                "success-value assertion confirmed an error path: {discriminate:?}"
            ));
        }
        for text in [
            "assert!(matches!(rdr.read(&mut buf), Err(_)));",
            "assert_eq!(read_all(rdr).unwrap_err().kind(), Other);",
            "assert_eq!(rdr.last_error(), Some(ReadError::Closed));",
        ] {
            let failing = test_with_assertions(
                "reports_read_error",
                vec![oracle(text, OracleKind::ExactValue, OracleStrength::Strong)],
            );
            let (_, discriminate, _) =
                reveal_evidence(&probe, &[(&failing, RelationReason::DirectOwnerCall)]);
            if discriminate.state != StageState::Weak
                || !discriminate.summary.contains("identity_unresolved")
            {
                return Err(format!(
                    "error-observing assertion `{text}` lost token observation or incorrectly acquired identity: {discriminate:?}"
                ));
            }
        }
        Ok(())
    }

    /// Diagnostic operands cannot turn a success check into an error observer,
    /// including diagnostic expressions that the producer used to type as errors.
    #[test]
    fn error_path_diagnostics_do_not_confirm_observation() -> Result<(), String> {
        let probe = probe(ProbeFamily::ErrorPath, "let n = rdr.read(&mut buf)?;");
        for text in [
            r#"assert_eq!(rdr.len(), 10);"#,
            r#"assert_eq!(rdr.len(), 10, "read mismatch");"#,
            r#"assert_eq!(rdr.len(), 10, "read error");"#,
            r##"assert_eq!(rdr.len(), 10, r#"read "error", (Err(_))"#);"##,
            r#"assert_eq!(rdr.len(), 10, "read \"error\", (panic)");"#,
            r#"assert_eq!(rdr.len(), 10, "{}", read_error);"#,
            r#"assert_eq!(rdr.len(), 10, "{:?}", Err::<(), _>(ReadError::Closed));"#,
            r#"assert_eq!(rdr.len(), 10, "assert!(matches!(rdr, Err(ReadError::Closed)))");"#,
            r#"assert_eq![rdr.len(), 10, "read error"];"#,
            r#"assert!{rdr.len() == 10, "read error"};"#,
            r#"assert_eq!(rdr.len() /* read error */, 10);"#,
        ] {
            let classification = crate::analysis::extract::classify_assertion(text);
            let test = test_with_assertions(
                "reads_successfully",
                vec![oracle(text, classification.kind, classification.strength)],
            );
            let (_, discriminate, _) =
                reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
            if discriminate.state != StageState::Weak {
                return Err(format!(
                    "diagnostic `{text}` confirmed an error path: {discriminate:?}"
                ));
            }
        }
        Ok(())
    }

    /// A test-local identifier that merely contains an error lexeme
    /// (`error_count`, `nonerror`) is not an error observer. #4748 excluded
    /// diagnostics; this residual is operand position (#5255).
    #[test]
    fn error_path_operand_error_lexeme_does_not_confirm_observation() -> Result<(), String> {
        let probe = probe(ProbeFamily::ErrorPath, "let n = rdr.read(&mut buf)?;");
        for text in [
            "assert_eq!((rdr.len(), error_count), (10, 0));",
            "assert_eq!(rdr.len(), error_count);",
            "assert_eq!(rdr.len(), err_count);",
            "assert_eq!((rdr.len(), nonerror), (10, 0));",
        ] {
            let classification = crate::analysis::extract::classify_assertion(text);
            let test = test_with_assertions(
                "reads_successfully",
                vec![oracle(text, classification.kind, classification.strength)],
            );
            let (_, discriminate, _) =
                reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
            if discriminate.state != StageState::Weak {
                return Err(format!(
                    "operand error lexeme `{text}` confirmed an error path: {discriminate:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn error_path_diagnostic_tokens_cannot_pin_the_changed_error() -> Result<(), String> {
        // The operand observes an error, but only the message names the changed reader.
        let read = probe(ProbeFamily::ErrorPath, "let n = rdr.read(&mut buf)?;");
        let text = r#"assert_eq!(unrelated.unwrap_err().kind(), Other, "rdr read buf");"#;
        let test = test_with_assertions(
            "checks_another_error",
            vec![oracle(text, OracleKind::ExactValue, OracleStrength::Strong)],
        );
        let (_, discriminate, _) =
            reveal_evidence(&read, &[(&test, RelationReason::DirectOwnerCall)]);
        if discriminate.state != StageState::Weak {
            return Err(format!(
                "diagnostic tokens pinned changed reader: {discriminate:?}"
            ));
        }
        let variant = probe(ProbeFamily::ErrorPath, "return Err(ReadError::Closed);");
        let text = r#"assert_eq!(rdr, Err(ReadError::Busy), "Closed");"#;
        let test = test_with_assertions(
            "checks_sibling_variant",
            vec![oracle(
                text,
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&variant, &[(&test, RelationReason::DirectOwnerCall)]);
        if discriminate.state == StageState::Yes {
            return Err(format!(
                "diagnostic pinned sibling variant: {discriminate:?}"
            ));
        }
        Ok(())
    }

    /// #7063: the discriminate stage of `probe`, read at `expression`,
    /// against `test` when the owner-return pin admits every `assert_eq!`
    /// (`pinned`) or none.
    fn discriminate_with_owner_pin(
        probe: &Probe,
        expression: &str,
        test: &TestSummary,
        pinned: bool,
    ) -> StageEvidence {
        let pin = move |_: &TestSummary, assertion: &OracleFact| {
            pinned && assertion.text.starts_with("assert_eq!")
        };
        reveal_evidence_with_expression(
            probe,
            expression,
            &[(test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                assertion_has_known_implicit_observer: &|_, _| None,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &pin,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        )
        .1
    }

    /// #7063 rule 7: a RIPR-SPEC-0231 sibling exclusion on the owner call
    /// (`assert_ne!(owner(..), Err(E::Sibling { .. }))`) observes that the
    /// changed result is not the sibling; it says nothing about the changed
    /// variant's payload, so it confirms a changed variant but not a change
    /// that may sit only in the payload.
    #[test]
    fn a_sibling_exclusion_does_not_confirm_a_payload_only_change() {
        let changed = "return Err(ConfigError::MissingEquals { line: idx + 1 });";
        let with_before = |before: Option<&str>| Probe {
            before: before.map(str::to_string),
            after: Some(changed.to_string()),
            ..owned_probe(ProbeFamily::ErrorPath, changed, "parse_pairs")
        };
        for text in [
            "assert_ne!(parse_pairs(\"port\"), Err(ConfigError::EmptyKey { line: 1 }));",
            "assert!(!matches!(parse_pairs(\"port\"), Err(ConfigError::EmptyKey { .. })));",
        ] {
            let test = test_with_assertions(
                "port_is_not_an_empty_key",
                vec![oracle(
                    text,
                    OracleKind::RelationalCheck,
                    OracleStrength::Weak,
                )],
            );
            let variant_changed = with_before(Some(
                "return Err(ConfigError::DuplicateKey { line: idx + 1 });",
            ));
            let seen = discriminate_with_owner_pin(&variant_changed, changed, &test, false);
            assert!(
                !seen.summary.contains("observation_unverified"),
                "{text}: a changed variant is confirmed by the exclusion: {seen:?}"
            );
            for before in [
                Some("return Err(ConfigError::MissingEquals { line: line_no });"),
                None,
            ] {
                let payload_only = with_before(before);
                let unseen = discriminate_with_owner_pin(&payload_only, changed, &test, false);
                assert!(
                    unseen.summary.contains("observation_unverified"),
                    "{text} {before:?}: a payload-only change was confirmed: {unseen:?}"
                );
            }
        }
    }

    /// #7063: a changed construction whose payload may be all that changed
    /// (`line: line_no` -> `line: idx + 1`) is not observed by a variant-only
    /// oracle: `matches!(r, Err(E::V { .. }))`, a guarded match on the
    /// variant, or an `assert_eq!` the owner-return pin refused. Only the
    /// admitted whole-value owner pin confirms it. A changed variant is still
    /// seen by a variant pin.
    #[test]
    fn a_payload_change_needs_the_whole_value_owner_pin() -> Result<(), String> {
        let reveal = |probe: &Probe, test: &TestSummary, pinned: bool| {
            let pin = move |_: &TestSummary, assertion: &OracleFact| {
                pinned && assertion.text.starts_with("assert_eq!")
            };
            reveal_evidence_with_expression(
                probe,
                &probe.expression,
                &[(test, RelationReason::DirectOwnerCall)],
                &[],
                &|_, _| false,
                &|_, _| false,
                &ReturnOracleAdmission {
                    recording_double_observed: &|_, _| false,
                    assertion_has_known_implicit_observer: &|_, _| None,
                    owner_return_pin_required: false,
                    returned_closure_pin_required: false,
                    primitive_bool_projected_result_identity: &|_, _| false,
                    owner_return_pin: &pin,
                    fixture_receiver_pin: &|_, _| false,
                    wrapper_return_pin: &|_, _| false,
                    reached_tail_pin: &|_, _| false,
                    assertion_admitted: &|_, _| true,
                    sibling_exclusion_admitted: &|_, _| true,
                    proximity_may_reach_owner: &|_| false,
                    assertion_pins_other_function: &|_, _| false,
                    closed_constant_call: &|_, _, _| false,
                    owner_parameters: &[],
                    expected_reaches_owner: &|_, _| false,
                    expected_operand_value: &|_, _| None,
                    effect_state_carried: &|_, _| true,
                    effect_observer_identity: &|_, _| false,
                    value_observer_identity: &|_, _| false,
                    setter_writes_field: &|_, _, _| true,
                    collection_argument_observed: &|_, _| false,
                    successful_push_call: &|_, _| false,
                    pushed_literal_observed: &|_, _| false,
                    assigned_field_observed: &|_, _| false,
                    out_parameter_read: &|_, _| None,
                    getter_reads_field: &|_, _, _| false,
                    getter_reads_key: &|_, _, _| None,
                    owner_argument_names: &[],
                    owner_returns_value: true,
                    record_field_line: None,
                    owner_may_exit_before_probe: false,
                    constructor_starts_empty: &|_, _, _| false,
                    call_cannot_store: &|_, _, _, _| None,
                    captured_log_exact_membership_confirms: &|_, _| false,
                },
                None,
            )
            .1
        };
        let changed = "return Err(ConfigError::MissingEquals { line: idx + 1 });";
        let payload_only = |family: ProbeFamily| Probe {
            before: Some("return Err(ConfigError::MissingEquals { line: line_no });".to_string()),
            after: Some(changed.to_string()),
            ..owned_probe(family, changed, "parse_pairs")
        };
        let whole = test_with_assertions(
            "missing_equals_reports_its_line",
            vec![oracle(
                "assert_eq!(parse_pairs(\"port 9000\"), Err(ConfigError::MissingEquals { line: 1 }));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let variant_only = test_with_assertions(
            "missing_equals_is_reported",
            vec![oracle(
                "assert!(matches!(parse_pairs(\"port 9000\"), Err(ConfigError::MissingEquals { .. })));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
            // Positive: the admitted whole-value pin confirms the payload.
            let pinned = reveal(&payload_only(family.clone()), &whole, true);
            if pinned.state != StageState::Yes {
                return Err(format!(
                    "{family:?}: whole-value pin must confirm: {pinned:?}"
                ));
            }
            // The same `assert_eq!` without an admitted pin names the
            // variant but not, for ripr, the payload's source.
            let refused = reveal(&payload_only(family.clone()), &whole, false);
            if refused.state == StageState::Yes {
                return Err(format!(
                    "{family:?}: unpinned equality confirmed: {refused:?}"
                ));
            }
            // A variant-only `matches!` never sees a payload change.
            let loose = reveal(&payload_only(family.clone()), &variant_only, true);
            if loose.state == StageState::Yes {
                return Err(format!(
                    "{family:?}: variant-only oracle confirmed: {loose:?}"
                ));
            }
            // An unknown old text is held to the payload rule too.
            let unknown_before = Probe {
                before: None,
                ..payload_only(family.clone())
            };
            let unknown = reveal(&unknown_before, &variant_only, true);
            if unknown.state == StageState::Yes {
                return Err(format!(
                    "{family:?}: unknown old text confirmed: {unknown:?}"
                ));
            }
            // A changed variant is what a variant pin sees.
            let variant_changed = Probe {
                before: Some("return Err(ConfigError::EmptyKey { line: line_no });".to_string()),
                ..payload_only(family.clone())
            };
            let seen = reveal(&variant_changed, &variant_only, false);
            if seen.state != StageState::Yes {
                return Err(format!(
                    "{family:?}: changed variant must confirm: {seen:?}"
                ));
            }
            // An unknown old text with the admitted pin confirms.
            let unknown_pinned = reveal(&unknown_before, &whole, true);
            if unknown_pinned.state != StageState::Yes {
                return Err(format!(
                    "{family:?}: pinned unknown old text must confirm: {unknown_pinned:?}"
                ));
            }
        }
        // The old and new paths name one variant by their two trailing
        // segments: a re-qualified path (`crate::ConfigError::..`) with a
        // changed payload is still a payload-only change.
        for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
            let requalified_text =
                "return Err(crate::ConfigError::MissingEquals { line: idx + 1 });";
            let requalified = Probe {
                before: Some(
                    "return Err(ConfigError::MissingEquals { line: line_no });".to_string(),
                ),
                after: Some(requalified_text.to_string()),
                ..owned_probe(family.clone(), requalified_text, "parse_pairs")
            };
            let loose = reveal(&requalified, &variant_only, false);
            if loose.state == StageState::Yes {
                return Err(format!(
                    "{family:?}: re-qualified payload change confirmed: {loose:?}"
                ));
            }
        }
        // Named residual (RIPR-SPEC-0197 early error-variant pins, rule 7):
        // a `.ok_or(E::V(x))?` builds the variant inside a `?`, which no
        // early error-variant gate admits, so even a written-out equality
        // on the owner call does not confirm its payload.
        let ok_or = "let v = slot.ok_or(ConfigError::MissingLine(idx + 1))?;";
        let ok_or_probe = Probe {
            before: Some("let v = slot.ok_or(ConfigError::MissingLine(line_no))?;".to_string()),
            after: Some(ok_or.to_string()),
            ..owned_probe(ProbeFamily::ErrorPath, ok_or, "parse_pairs")
        };
        let ok_or_whole = test_with_assertions(
            "missing_line_reports_its_line",
            vec![oracle(
                "assert_eq!(parse_pairs(\"port 9000\"), Err(ConfigError::MissingLine(1)));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let residual = reveal(&ok_or_probe, &ok_or_whole, false);
        if residual.state == StageState::Yes {
            return Err(format!("`ok_or(..)?` payload confirmed: {residual:?}"));
        }
        // Named residual: a literal-field pattern pins one field by
        // `matches!`, not the whole value, so it does not confirm either.
        let field_pattern = test_with_assertions(
            "missing_equals_names_line_two",
            vec![oracle(
                "assert!(matches!(parse_pairs(\"a = 1\\nport\"), Err(ConfigError::MissingEquals { line: 2 })));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
            let pattern = reveal(&payload_only(family.clone()), &field_pattern, false);
            if pattern.state == StageState::Yes {
                return Err(format!(
                    "{family:?}: literal-field pattern confirmed: {pattern:?}"
                ));
            }
        }
        Ok(())
    }

    /// A deleted call on a binding the owner introduces (`let table = ..;
    /// table.validate()?;`, regex `dfa.accels.validate()?`) is not observed by
    /// a test's same-named local. A parameter receiver (`cache.insert(..)` on
    /// `cache: &mut Cache`) and the target's method token still confirm.
    #[test]
    fn effect_target_rooted_at_an_owner_local_needs_more_than_the_local_name() -> Result<(), String>
    {
        let owner_locals = vec!["table".to_string()];
        let reveal = |probe: &Probe, test: &TestSummary| {
            reveal_evidence_with_expression(
                probe,
                &probe.expression,
                &[(test, RelationReason::DirectOwnerCall)],
                &owner_locals,
                &|_, _| false,
                &|_, _| false,
                &ReturnOracleAdmission {
                    recording_double_observed: &|_, _| false,
                    owner_return_pin_required: false,
                    returned_closure_pin_required: false,
                    primitive_bool_projected_result_identity: &|_, _| false,
                    owner_return_pin: &|_, _| false,
                    fixture_receiver_pin: &|_, _| false,
                    wrapper_return_pin: &|_, _| false,
                    reached_tail_pin: &|_, _| false,
                    assertion_admitted: &|_, _| true,
                    assertion_has_known_implicit_observer: &|_, _| None,
                    sibling_exclusion_admitted: &|_, _| true,
                    proximity_may_reach_owner: &|_| false,
                    assertion_pins_other_function: &|_, _| false,
                    closed_constant_call: &|_, _, _| false,
                    owner_parameters: &[],
                    expected_reaches_owner: &|_, _| false,
                    expected_operand_value: &|_, _| None,
                    effect_state_carried: &|_, _| true,
                    effect_observer_identity: &|_, _| false,
                    value_observer_identity: &|_, _| false,
                    setter_writes_field: &|_, _, _| true,
                    collection_argument_observed: &|_, _| false,
                    successful_push_call: &|_, _| false,
                    pushed_literal_observed: &|_, _| false,
                    assigned_field_observed: &|_, _| false,
                    out_parameter_read: &|_, _| None,
                    getter_reads_field: &|_, _, _| false,
                    getter_reads_key: &|_, _, _| None,
                    owner_argument_names: &[],
                    owner_returns_value: true,
                    record_field_line: None,
                    owner_may_exit_before_probe: false,
                    constructor_starts_empty: &|_, _, _| false,
                    call_cannot_store: &|_, _, _, _| None,
                    captured_log_exact_membership_confirms: &|_, _| false,
                },
                None,
            )
            .1
        };
        let deletion = probe(ProbeFamily::CallDeletion, "table.validate()?;");
        let same_name = test_with_assertions(
            "keeps_rows",
            vec![oracle(
                "assert_eq!(table.total(), 3);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let discriminate = reveal(&deletion, &same_name);
        if discriminate.state != StageState::Weak {
            return Err(format!(
                "owner-local name confirmed a deleted call: {discriminate:?}"
            ));
        }
        let names_method = test_with_assertions(
            "validates",
            vec![oracle(
                "assert_eq!(table.validate(), Ok(()));",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let method = reveal(&deletion, &names_method);
        if method.state != StageState::Weak || !method.summary.contains("identity_unresolved") {
            return Err(format!(
                "a method token without bound identity stays weak: {method:?}"
            ));
        }
        let parameter = probe(ProbeFamily::CallDeletion, "cache.insert(\"k\", value);");
        let parameter_observer = test_with_assertions(
            "stores",
            vec![oracle(
                "assert_eq!(cache.inserted, vec![1]);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let parameter = reveal(&parameter, &parameter_observer);
        if parameter.state != StageState::Weak || !parameter.summary.contains("identity_unresolved")
        {
            return Err(format!(
                "a parameter token without bound identity stays weak: {parameter:?}"
            ));
        }
        Ok(())
    }

    /// #6773 review: the clone-field missing-field cleanup reads reveal's
    /// credited owner-pin outcome. A name-only test that holds
    /// `assert_eq!(w.clone(), w)` next to a reach-bearing test supplies no
    /// oracle, so the pin is not credited; neither is it through a foreign
    /// same-name import or a cross-package same-name definition. A
    /// reach-bearing test holding the same assertion credits it.
    #[test]
    fn a_clone_field_owner_pin_is_credited_only_through_reveals_gates() -> Result<(), String> {
        let mut probe = probe(ProbeFamily::FieldConstruction, "start: self.start,");
        probe.owner = Some(SymbolId(
            "src/lib.rs::impl Clone for Window::clone".to_string(),
        ));
        let pinned_text = "assert_eq!(w.clone(), w);";
        let pinned = test_with_assertions(
            "clone_round_trip",
            vec![oracle(
                pinned_text,
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let reach = test_with_assertions(
            "builds_a_window",
            vec![oracle(
                "assert!(w.is_open());",
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
            )],
        );
        let pin = |_: &TestSummary, assertion: &OracleFact| assertion.text == pinned_text;
        let credited = |related: &[(&TestSummary, RelationReason)],
                        import: &dyn Fn(&TestSummary, &str) -> bool,
                        package: &dyn Fn(&TestSummary, &str) -> bool| {
            reveal_outcome(
                &probe,
                &probe.expression,
                related,
                &[],
                import,
                package,
                &ReturnOracleAdmission {
                    recording_double_observed: &|_, _| false,
                    owner_return_pin_required: false,
                    returned_closure_pin_required: false,
                    primitive_bool_projected_result_identity: &|_, _| false,
                    owner_return_pin: &pin,
                    fixture_receiver_pin: &|_, _| false,
                    wrapper_return_pin: &|_, _| false,
                    reached_tail_pin: &|_, _| false,
                    assertion_admitted: &|_, _| true,
                    assertion_has_known_implicit_observer: &|_, _| None,
                    sibling_exclusion_admitted: &|_, _| true,
                    proximity_may_reach_owner: &|_| false,
                    assertion_pins_other_function: &|_, _| false,
                    closed_constant_call: &|_, _, _| false,
                    owner_parameters: &[],
                    expected_reaches_owner: &|_, _| false,
                    expected_operand_value: &|_, _| None,
                    effect_state_carried: &|_, _| true,
                    effect_observer_identity: &|_, _| false,
                    value_observer_identity: &|_, _| false,
                    setter_writes_field: &|_, _, _| true,
                    collection_argument_observed: &|_, _| false,
                    successful_push_call: &|_, _| false,
                    pushed_literal_observed: &|_, _| false,
                    assigned_field_observed: &|_, _| false,
                    out_parameter_read: &|_, _| None,
                    getter_reads_field: &|_, _, _| false,
                    getter_reads_key: &|_, _, _| None,
                    owner_argument_names: &[],
                    owner_returns_value: true,
                    record_field_line: None,
                    owner_may_exit_before_probe: false,
                    constructor_starts_empty: &|_, _, _| false,
                    call_cannot_store: &|_, _, _, _| None,
                    captured_log_exact_membership_confirms: &|_, _| false,
                },
                None,
                None,
                &|_| false,
            )
            .owner_pin_credited
        };
        let never = |_: &TestSummary, _: &str| false;
        let always = |_: &TestSummary, _: &str| true;
        if !credited(
            &[(&pinned, RelationReason::DirectOwnerCall)],
            &never,
            &never,
        ) {
            return Err("a reach-bearing test's owner pin must be credited".to_string());
        }
        for name_only in [
            RelationReason::WeakTokenSubstring,
            RelationReason::OwnerNamedTest,
        ] {
            if credited(
                &[
                    (&pinned, name_only),
                    (&reach, RelationReason::DirectOwnerCall),
                ],
                &never,
                &never,
            ) {
                return Err(format!(
                    "{name_only:?} test credited the owner pin next to a reach-bearing test"
                ));
            }
        }
        if credited(
            &[(&pinned, RelationReason::DirectOwnerCall)],
            &always,
            &never,
        ) || credited(
            &[(&pinned, RelationReason::DirectOwnerCall)],
            &never,
            &always,
        ) {
            return Err("a same-name import or package definition must defeat the pin".to_string());
        }
        Ok(())
    }

    #[test]
    fn name_only_test_cannot_supply_the_oracle_for_reach_from_another_test() -> Result<(), String> {
        let probe = probe(ProbeFamily::ReturnValue, "compute_score(input)");
        // Token-confirmed and strong on its own: #4404's single-assertion
        // binding does not stop it, only its relation can.
        let confirmed_exact = oracle(
            "assert_eq!(compute_score, 42);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        let weak = oracle(
            "assert!(compute_score(input).is_ok());",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        );
        let proximity_test = test_with_assertions("compute_score_named", vec![confirmed_exact]);
        let owner_test = test_with_assertions("calls_owner", vec![weak]);
        for name_only in [
            RelationReason::WeakTokenSubstring,
            RelationReason::OwnerNamedTest,
        ] {
            for related in [
                vec![
                    (&proximity_test, name_only),
                    (&owner_test, RelationReason::DirectOwnerCall),
                ],
                vec![
                    (&owner_test, RelationReason::DirectOwnerCall),
                    (&proximity_test, name_only),
                ],
            ] {
                let (_, discriminate, _) = reveal_evidence(&probe, &related);
                if discriminate.state == StageState::Yes {
                    return Err(format!(
                        "{name_only:?} test supplied the oracle for reach from another test: {discriminate:?}"
                    ));
                }
            }
        }
        // A same-file or same-module test commonly reaches a private helper
        // through the module's entry point, so it keeps crediting when it may
        // reach the owner (#9167: one that cannot, no longer does).
        for proximity in [RelationReason::SameTestFile, RelationReason::SameModule] {
            let (_, discriminate, _) = reveal_evidence_proximity_reach(
                &probe,
                &[
                    (&proximity_test, proximity),
                    (&owner_test, RelationReason::DirectOwnerCall),
                ],
                &|_| true,
            );
            if discriminate.state != StageState::Weak {
                return Err(format!(
                    "{proximity:?} test acquired sink identity from possible reach alone: {discriminate:?}"
                ));
            }
        }
        // With no reach-bearing relation, reach itself stays weak or absent
        // (reach.rs), so the proximity oracle keeps its old reading here.
        // An assertionless same-file or same-module neighbour supplies no
        // reach either, so it must not switch the rule on.
        let bystander = test_with_assertions("same_file_bystander", Vec::new());
        for related in [
            vec![(&proximity_test, RelationReason::OwnerNamedTest)],
            vec![
                (&bystander, RelationReason::SameModule),
                (&proximity_test, RelationReason::OwnerNamedTest),
            ],
        ] {
            let (_, discriminate, _) = reveal_evidence(&probe, &related);
            if discriminate.state != StageState::Weak {
                return Err(format!(
                    "name-only relation acquired unproved identity: {discriminate:?}"
                ));
            }
        }
        // #9169: a name-token neighbour (`count_test` beside a changed
        // `count_zero`) pins other functions, so it never credits an oracle,
        // reach-bearing test or not.
        for related in [
            vec![(&proximity_test, RelationReason::WeakTokenSubstring)],
            vec![
                (&bystander, RelationReason::SameTestFile),
                (&proximity_test, RelationReason::WeakTokenSubstring),
            ],
        ] {
            let (_, discriminate, _) = reveal_evidence(&probe, &related);
            if discriminate.state == StageState::Yes {
                return Err(format!(
                    "a name-token relation credited an oracle: {discriminate:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn equally_strong_confirmed_oracle_preserves_discrimination_in_either_order()
    -> Result<(), String> {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "compute_score(input)",
            "compute_score",
        );
        let unrelated = oracle(
            "assert_eq!(unrelated, 42);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        let aligned = oracle(
            "assert_eq!(compute_score(input), 42);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        for assertions in [
            vec![unrelated.clone(), aligned.clone()],
            vec![aligned, unrelated],
        ] {
            let test = test_with_assertions("exact_owner_observer", assertions);
            let (_, discriminate, _) =
                reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
            if discriminate.state != StageState::Yes {
                return Err(format!(
                    "confirmed exact oracle lost discrimination: {discriminate:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn reveal_evidence_keeps_assertionless_related_test_without_observe_signal() {
        let probe = probe(ProbeFamily::ReturnValue, "score");
        let test = test_with_assertions("score_returns_value", Vec::new());
        let (observe, discriminate, related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(observe.state, StageState::No);
        assert_eq!(discriminate.state, StageState::No);
        assert_eq!(related.len(), 1);
        assert_eq!(related[0].name, "score_returns_value");
        assert_eq!(related[0].oracle, None);
    }

    // #9122: a same-file assertion macro earns only an unknown-strength fact.
    // Crediting it must never read as a weak or exact discriminator, however
    // little the macro's body actually pins.
    #[test]
    fn local_assertion_macro_credit_never_reads_as_a_discriminator() {
        for family in [ProbeFamily::ReturnValue, ProbeFamily::Predicate] {
            let probe = probe(family, "score");
            let macro_test = test_with_assertions(
                "score_through_macro",
                vec![oracle(
                    "assert_tautology!(score())",
                    OracleKind::Unknown,
                    OracleStrength::Unknown,
                )],
            );
            let (observe, discriminate, _) =
                reveal_evidence(&probe, &[(&macro_test, RelationReason::DirectOwnerCall)]);

            assert!(
                !matches!(discriminate.state, StageState::Yes | StageState::Weak),
                "macro credit raised the discriminator to {:?}",
                discriminate.state
            );
            let yes = StageEvidence::new(StageState::Yes, Confidence::High, "stage");
            let class = crate::analysis::classify::decision::classify(
                &yes,
                &yes,
                &yes,
                &observe,
                &discriminate,
                &probe,
            );
            assert_ne!(
                class,
                crate::domain::ExposureClass::Exposed,
                "macro credit must never classify as exposed"
            );
        }
    }

    #[test]
    fn reveal_evidence_records_matching_assertions_and_sorts_related_tests() {
        let probe = owned_probe(
            ProbeFamily::ErrorPath,
            "return Err(AuthError::RevokedToken);",
            "score",
        );
        let late = test_with_assertions(
            "z_error_path",
            vec![oracle(
                "assert!(score(\"\").is_err());",
                OracleKind::BroadError,
                OracleStrength::Weak,
            )],
        );
        let early = test_with_assertions(
            "a_error_path",
            vec![oracle(
                "assert_matches!(score(\"\"), Err(AuthError::RevokedToken));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (observe, discriminate, related) = reveal_evidence(
            &probe,
            &[
                (&late, RelationReason::DirectOwnerCall),
                (&early, RelationReason::DirectOwnerCall),
            ],
        );

        assert_eq!(observe.state, StageState::Yes);
        assert_eq!(discriminate.state, StageState::Yes);
        assert_eq!(related.len(), 2);
        assert_eq!(related[0].name, "a_error_path");
        assert_eq!(related[0].oracle_strength, OracleStrength::Strong);
        assert_eq!(related[1].name, "z_error_path");
    }

    /// #4760: per-assertion rows stay under the render cap. When one test has
    /// more matching oracles than the cap, unique tests still occupy a slot.
    #[test]
    fn related_tests_cap_keeps_a_second_test_when_one_test_has_many_oracles() {
        let probe = probe(ProbeFamily::ReturnValue, "(0, self.iter.size_hint().1)");
        let multi = test_with_assertions(
            "combinations_inexact_size_hints",
            (0..9)
                .map(|index| {
                    oracle(
                        &format!("assert_eq!(it.size_hint().1, Some({index}));"),
                        OracleKind::ExactValue,
                        OracleStrength::Strong,
                    )
                })
                .collect(),
        );
        let other = test_with_assertions(
            "while_some_is_untested",
            // A value read: a literal-only assertion would match nothing
            // (#14968) and leave no oracle row to pack.
            vec![oracle(
                "assert_eq!(it.next(), None);",
                OracleKind::Unknown,
                OracleStrength::Unknown,
            )],
        );
        let (_, _, related) = reveal_evidence(
            &probe,
            &[
                (&multi, RelationReason::DirectOwnerCall),
                (&other, RelationReason::SameTestFile),
            ],
        );

        let named: Vec<&str> = related.iter().map(|test| test.name.as_str()).collect();
        assert_eq!(
            related.len(),
            RELATED_TESTS_RENDER_CAP,
            "packed to the render cap: {named:?}"
        );
        assert!(
            named.contains(&"while_some_is_untested"),
            "a second test must survive the 8-row cap: {named:?}"
        );
    }

    #[test]
    fn reveal_evidence_lists_a_test_whose_assertions_do_not_match_as_a_miss() {
        let probe = probe(ProbeFamily::StaticUnknown, "opaque_changed_expr");
        let test = test_with_assertions(
            "opaque_behavior",
            vec![
                oracle(
                    "assert_eq!(unrelated, 3);",
                    OracleKind::Unknown,
                    OracleStrength::Unknown,
                ),
                oracle(
                    "assert!(other_value);",
                    OracleKind::Unknown,
                    OracleStrength::Unknown,
                ),
            ],
        );
        let (observe, discriminate, related) =
            reveal_evidence(&probe, &[(&test, RelationReason::WeakTokenSubstring)]);

        // Unmatched assertions still supply no oracle (#5344): the stages
        // stay `no`. The examined test is listed, marked as a miss, with its
        // first assertion as the checked text and no oracle strength.
        assert_eq!(observe.state, StageState::No);
        assert_eq!(discriminate.state, StageState::No);
        assert_eq!(related.len(), 1);
        assert_eq!(related[0].name, "opaque_behavior");
        assert_eq!(
            related[0].miss,
            Some(RelatedTestMiss::AssertionNotObserving)
        );
        assert!(related[0].is_examined_only());
        assert_eq!(
            related[0].oracle.as_deref(),
            Some("assert_eq!(unrelated, 3);")
        );
        assert_eq!(related[0].oracle_strength, OracleStrength::None);
        assert_eq!(related[0].oracle_kind, OracleKind::Unknown);
    }

    /// #5344 review: examined misses must not enter the unique-test packing.
    /// One test with two matched rows (weak, then strong) plus seven examined
    /// misses: both oracle rows survive, the misses fill the slots left.
    #[test]
    fn examined_misses_never_push_a_second_oracle_row_out_of_the_window() {
        let probe = probe(ProbeFamily::StaticUnknown, "score");
        let exact = test_with_assertions(
            "check_exact",
            vec![
                oracle(
                    "assert!(score > 0);",
                    OracleKind::Unknown,
                    OracleStrength::Weak,
                ),
                oracle(
                    "assert_eq!(score, 3);",
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                ),
            ],
        );
        let misses: Vec<_> = (0..7)
            .map(|idx| {
                test_with_assertions(
                    &format!("aaa_miss_{idx}"),
                    vec![
                        oracle(
                            "assert!(other);",
                            OracleKind::Unknown,
                            OracleStrength::Unknown,
                        ),
                        oracle(
                            "assert!(more);",
                            OracleKind::Unknown,
                            OracleStrength::Unknown,
                        ),
                    ],
                )
            })
            .collect();
        let mut related_input = vec![(&exact, RelationReason::DirectOwnerCall)];
        related_input.extend(misses.iter().map(|test| (test, RelationReason::SameModule)));
        let (_, _, related, total) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &related_input,
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_eq!(total, 9);
        assert_eq!(related.len(), 8);
        let exact_rows: Vec<_> = related
            .iter()
            .filter(|test| test.name == "check_exact")
            .filter_map(|test| test.oracle.as_deref())
            .collect();
        assert_eq!(
            exact_rows,
            vec!["assert!(score > 0);", "assert_eq!(score, 3);"],
            "{related:?}"
        );
        assert_eq!(
            related
                .iter()
                .filter(|test| test.is_examined_only())
                .count(),
            6
        );
    }

    #[test]
    fn a_matched_test_ranks_ahead_of_an_examined_miss_and_keeps_its_window_slot() {
        // Eight matched tests fill the render window; a ninth test whose
        // assertions do not match must not displace any of them.
        let probe = probe(ProbeFamily::StaticUnknown, "score");
        let matched: Vec<_> = (0..8)
            .map(|idx| {
                test_with_assertions(
                    &format!("matched_{idx}"),
                    vec![oracle(
                        "assert_eq!(score, 3);",
                        OracleKind::ExactValue,
                        OracleStrength::Strong,
                    )],
                )
            })
            .collect();
        let miss = test_with_assertions(
            "aaa_examined_miss",
            vec![
                oracle(
                    "assert!(other);",
                    OracleKind::Unknown,
                    OracleStrength::Unknown,
                ),
                oracle(
                    "assert!(more);",
                    OracleKind::Unknown,
                    OracleStrength::Unknown,
                ),
            ],
        );
        let mut related_input: Vec<_> = matched
            .iter()
            .map(|test| (test, RelationReason::DirectOwnerCall))
            .collect();
        related_input.insert(0, (&miss, RelationReason::DirectOwnerCall));
        let (_, _, related, total) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &related_input,
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_eq!(total, 9, "every examined test is counted");
        assert_eq!(related.len(), 8);
        assert!(
            related.iter().all(|test| test.is_contributing()),
            "the miss is outside the window: {related:?}"
        );
    }

    #[test]
    fn return_lexical_confirmation_uses_operands_not_diagnostics() {
        let tokens = vec!["verifies".to_string()];
        for (text, expected) in [
            ("assert_eq!(value, \"verifies\");", true),
            ("assert_eq!(value, \"other\", \"verifies\");", false),
            (
                "wrapper!(assert_eq!(value, \"other\", \"verifies\"));",
                true,
            ),
        ] {
            let assertion = oracle(text, OracleKind::ExactValue, OracleStrength::Strong);
            let (matched, confirmed) = assertion_matches_probe_detail(
                &tokens,
                &[],
                &[],
                None,
                &ProbeFamily::ReturnValue,
                &assertion,
                1,
                None,
            );
            assert!(matched, "assertion stays associated: {text}");
            assert_eq!(confirmed, expected, "{text}");
        }
    }

    #[test]
    fn assertion_matching_accepts_token_family_and_single_assertion_fallbacks() {
        let token_assertion = oracle(
            "assert_eq!(score, 3);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        );
        let (matched, has_token) = assertion_matches_probe_detail(
            &["score".to_string()],
            &[],
            &[],
            None,
            &ProbeFamily::StaticUnknown,
            &token_assertion,
            2,
            None,
        );
        assert!(matched, "token match must fire");
        assert!(has_token, "token match must set has_token_match");

        let family_assertion = oracle(
            "assert!(result.is_err());",
            OracleKind::BroadError,
            OracleStrength::Weak,
        );
        let (matched, has_token) = assertion_matches_probe_detail(
            &["err".to_string()],
            &[],
            &[],
            None,
            &ProbeFamily::ErrorPath,
            &family_assertion,
            2,
            None,
        );
        assert!(matched, "family match must fire");
        assert!(!has_token, "family-only match must not set has_token_match");

        let fallback_assertion = oracle(
            "assert!(ran);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        );
        let (matched, has_token) = assertion_matches_probe_detail(
            &["run".to_string()],
            &[],
            &[],
            None,
            &ProbeFamily::StaticUnknown,
            &fallback_assertion,
            1,
            None,
        );
        assert!(matched, "single-assertion fallback must fire");
        assert!(
            !has_token,
            "escape-hatch-only match must not set has_token_match"
        );

        let (matched, _) = assertion_matches_probe_detail(
            &["run".to_string()],
            &[],
            &[],
            None,
            &ProbeFamily::StaticUnknown,
            &fallback_assertion,
            2,
            None,
        );
        assert!(!matched, "fallback must not fire for assertion_count > 1");
    }

    // Literal-arm identity (#1714): an assertion supplying the arm's string
    // literal confirms a MatchArm probe with no `::` variant tokens.
    #[test]
    fn literal_assertion_confirms_literal_match_arm() {
        let aligned = oracle(
            "assert_eq!(route(\"sensor\"), \"sensor-v2\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        let (matched, has_token) = assertion_matches_probe_detail(
            &[],
            &[],
            &["sensor".to_string()],
            None,
            &ProbeFamily::MatchArm,
            &aligned,
            2,
            Some("route"),
        );
        assert!(matched, "literal overlap must associate");
        assert!(has_token, "owner-supplied pattern literal must confirm");
    }

    // Sibling rejection (#1714): a sibling arm's literals never overlap this
    // arm's expression, so the sibling oracle leaves it unverified.
    #[test]
    fn sibling_literal_assertion_does_not_confirm_changed_arm() {
        let sibling = oracle(
            "assert_eq!(route(\"focused-test\"), \"proof\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        let (matched, has_token) = assertion_matches_probe_detail(
            &[],
            &[],
            &["sensor".to_string()],
            None,
            &ProbeFamily::MatchArm,
            &sibling,
            2,
            Some("route"),
        );
        assert!(
            !has_token,
            "sibling literals must not confirm the changed arm"
        );
        let _ = matched;
    }

    // Shared result (#1714): a sibling returning the same result literal does
    // not select the changed arm, even though the literal overlaps.
    #[test]
    fn shared_result_literal_does_not_confirm_sibling_arm() {
        let shared = oracle(
            "assert_eq!(route(\"focused-test\"), \"sensor-v2\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        let (_, has_token) = assertion_matches_probe_detail(
            &[],
            &[],
            &["sensor".to_string()],
            None,
            &ProbeFamily::MatchArm,
            &shared,
            2,
            Some("route"),
        );
        assert!(
            !has_token,
            "result-side overlap must not confirm the changed arm"
        );
    }

    // Only a direct bare owner call in one of the two compared operands
    // supplies an observable literal input. Every other shape fails closed.
    #[test]
    fn owner_call_literal_scope_rejects_longer_callee_names() {
        for assertion in [
            "assert_eq!(reroute(\"sensor\"), 1);",
            "assert_eq!(other::route(\"sensor\"), 1);",
            "assert_eq!(other :: route(\"sensor\"), 1);",
            "assert_eq!(router.route(\"sensor\"), 1);",
            "assert_eq!(router . route(\"sensor\"), 1);",
            "assert_eq!(route(wrap(\"sensor\")), 1);",
            "assert_eq!(route(if false { \"sensor\" } else { \"focused-test\" }), 1);",
        ] {
            assert!(
                owner_call_literals(assertion, "route").is_empty(),
                "unsupported owner-call shape unexpectedly supplied an input: {assertion}"
            );
        }
        assert_eq!(
            owner_call_literals(
                "assert_eq!(route(\"focused-test\"), \"proof\", \"{}\", route(\"sensor\"));",
                "route"
            ),
            vec!["focused-test".to_string()]
        );
        assert_eq!(
            owner_call_literals("assert_eq!(route(\"sensor\"), \"v\");", "route"),
            vec!["sensor".to_string()]
        );
        assert_eq!(
            owner_call_literals("assert_eq!(\"v\", route(\"sensor\"));", "route"),
            vec!["sensor".to_string()]
        );
    }

    #[test]
    fn match_arm_guard_detection_masks_literals_and_comments() {
        assert!(match_arm_pattern_has_guard(
            "\"sensor\" if kind.len() > 10 => \"sensor-v2\""
        ));
        assert!(!match_arm_pattern_has_guard("\"if\" => \"literal\""));
        assert!(!match_arm_pattern_has_guard(
            "/* if */ \"sensor\" => \"sensor-v2\""
        ));
        assert!(!match_arm_pattern_has_guard("Mode::If => 1"));
    }

    #[test]
    fn match_arm_pattern_literals_ignore_comment_text() {
        assert_eq!(
            match_arm_pattern_literals("\"sensor\" /* \"focused-test\" */ => \"sensor-v2\""),
            vec!["sensor".to_string()]
        );
        assert_eq!(
            match_arm_pattern_literals(
                "\"sensor\" /* outer /* r#\"focused-test\"# */ tail */ => \"sensor-v2\""
            ),
            vec!["sensor".to_string()]
        );
        assert_eq!(
            match_arm_pattern_literals("\"sensor\" // \"focused-test\"\n => \"sensor-v2\""),
            vec!["sensor".to_string()]
        );
        assert_eq!(
            match_arm_pattern_literals("/* \"focused-test\" */ \"sensor\" => \"sensor-v2\""),
            vec!["sensor".to_string()]
        );
        assert_eq!(
            match_arm_pattern_literals("// \"focused-test\"\n\"sensor\" => \"sensor-v2\""),
            vec!["sensor".to_string()]
        );
        assert_eq!(
            match_arm_pattern_literals("\"/*\" => \"comment-like\""),
            vec!["/*".to_string()]
        );
        assert_eq!(
            match_arm_pattern_literals("r#\"//\"# => \"comment-like\""),
            vec!["//".to_string()]
        );
        // An unterminated comment swallows the separator, so no arm
        // identity is established at all (fail closed, not a partial
        // literal).
        assert_eq!(
            match_arm_pattern_literals("\"sensor\" /* unterminated => \"sensor-v2\""),
            Vec::<String>::new()
        );
    }

    #[test]
    fn match_arm_literal_confirmation_respects_owner_ambiguity_and_guards() {
        let aligned = oracle(
            "assert_eq!(route(\"sensor\"), \"sensor-v2\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        let empty = Vec::<String>::new();
        let pattern_literals = vec!["sensor".to_string()];
        let family = ProbeFamily::MatchArm;

        for (guarded, import_defeats_owner, cross_package_defeats_owner, expected) in [
            (false, false, false, true),
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
            (false, true, true, false),
        ] {
            let context = RevealMatchContext {
                probe_tokens: &empty,
                confirmation_tokens: None,
                effect_literals: &empty,
                match_arm_variants: &empty,
                match_arm_literals: &pattern_literals,
                match_arm_guarded: guarded,
                error_construction_variant: None,
                error_construction_qualifier: None,
                family: &family,
                wrapper_seam: false,
                owner_callee: Some("route"),
                arm_selector: None,
                arm_inputs_readable: false,
                arm_pattern_pinned: false,
                arm_lent_selected: false,
                arm_result_remapped: false,
                owner_scoped_tokens: &empty,
                owner_shadowed: false,
                sibling_excluded: false,
                owner_pin_required: false,
                removed_variant_arm: None,
                removed_variant_selected: false,
            };
            let (_, has_token) = assertion_matches_probe_detail_with_literals(
                &context,
                &aligned,
                2,
                import_defeats_owner,
                cross_package_defeats_owner,
                false,
                false,
            );
            assert_eq!(
                has_token, expected,
                "wrong confirmation: guarded={guarded} import={import_defeats_owner} cross_package={cross_package_defeats_owner}"
            );
        }
    }

    // A diagnostic message that spells the owner call binds no input: the
    // callee occurrence inside the message string is not a call.
    #[test]
    fn owner_call_literal_scope_rejects_call_text_inside_message() {
        assert!(
            owner_call_literals(
                "assert!(value == 1, \"route(\\\"sensor\\\") should hold\");",
                "route"
            )
            .is_empty()
        );
    }

    // Variable-bound inputs are not statically visible: `route(input)` with
    // no literal argument supplies nothing, so confirmation fails closed.
    #[test]
    fn owner_call_literal_scope_rejects_variable_bound_inputs() {
        assert!(
            owner_call_literals("assert_eq!(route(input), \"sensor-v2\");", "route").is_empty()
        );
    }

    // Diagnostic text (#1714): a pattern literal appearing only as assertion
    // message text is not an owner-supplied input.
    #[test]
    fn diagnostic_literal_does_not_confirm_changed_arm() {
        let diagnostic = oracle(
            "assert_eq!(route(\"focused-test\"), \"proof\", \"sensor\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        let (_, has_token) = assertion_matches_probe_detail(
            &[],
            &[],
            &["sensor".to_string()],
            None,
            &ProbeFamily::MatchArm,
            &diagnostic,
            2,
            Some("route"),
        );
        assert!(
            !has_token,
            "message-only literal must not confirm the changed arm"
        );
    }

    // RIPR-SPEC-0106 Control 2 (SIBLING-VARIANT): a Negative-pinning assertion
    // must not match a TooLarge error_path probe.
    #[test]
    fn sibling_variant_assertion_does_not_match_too_large_probe() {
        let sibling_assertion = oracle(
            "assert_eq!(err, CalcError::Negative);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        );
        // Probe expression names TooLarge; error_path_variant = Some("TooLarge").
        let (matched, has_token) = assertion_matches_probe_detail(
            &["CalcError".to_string(), "TooLarge".to_string()],
            &[],
            &[],
            Some("TooLarge"),
            &ProbeFamily::ErrorPath,
            &sibling_assertion,
            2,
            None,
        );
        assert!(
            !matched,
            "sibling-variant Negative assertion must not match TooLarge probe"
        );
        assert!(
            !has_token,
            "sibling-variant assertion must not set has_token_match for TooLarge probe"
        );
    }

    // #3700 (final consolidation): a wrapper error seam never confirms
    // observation from lexical matching — not from a callee-side exact Err
    // pin, not from a wrapper-invoking downcast pin, not from message text —
    // so the seam stays `weakly_exposed` (unverified observation) and the
    // typed `wrapper_error_binding_unresolved` limitation (attached by
    // `apply_wrapper_error_binding_limit`) is the honest outcome instead of
    // an escalating lexical binding heuristic.
    #[test]
    fn wrapper_seam_never_confirms_and_stays_weak_under_strongest_witnesses() {
        let wrapper_probe = probe(
            ProbeFamily::ErrorPath,
            "try_parse_summary(raw).map_err(Into::into)",
        );
        let binder = test_with_body_assertions(
            "try_parse_summary_pins_malformed_source",
            "let result = try_parse_summary(\"@bad;\");",
            vec![oracle(
                "if !matches!(result, Err(ParseSummaryError::MalformedSource)) {
return Err(\"callee pin\".into());
}",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let observer = test_with_body_assertions(
            "parse_summary_boxed_variant_propagates_malformed_source",
            "let error = parse_summary(\"@bad;\").err().ok_or(\"expected error\")?;",
            vec![oracle(
                "if !matches!(error.downcast_ref::<ParseSummaryError>(), Some(ParseSummaryError::MalformedSource)) {
return Err(\"boxed identity should survive\".into());
}",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (observe, discriminate, _) = reveal_evidence(
            &wrapper_probe,
            &[
                (&binder, RelationReason::OwnerNamedTest),
                (&observer, RelationReason::DirectOwnerCall),
            ],
        );
        assert_eq!(observe.state, StageState::Yes);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "a wrapper seam without a parseable variant must never read exposed from lexical heuristics"
        );
    }

    // #3700 removal-fails control for the typed path: the parseable-variant
    // site (`return Err(ParseSummaryError::MalformedSource);`) credits only
    // while the witness pins the exact variant against the callee's own
    // result. Removing the variant pin (broad is_err) drops the seam to
    // weakly_exposed — the pre-existing main behavior, no wrapper heuristics
    // involved.
    #[test]
    fn typed_variant_site_loses_credit_when_witness_pin_removed() {
        let typed_probe = owned_probe(
            ProbeFamily::ErrorPath,
            "return Err(ParseSummaryError::MalformedSource);",
            "try_parse_summary",
        );
        let exact_witness = test_with_body_assertions(
            "try_parse_summary_fails_closed_on_malformed_source",
            "let result = try_parse_summary(\"@bad;\");",
            vec![oracle(
                "if !matches!(try_parse_summary(\"@bad;\"), Err(ParseSummaryError::MalformedSource)) {
return Err(\"typed pin\".into());
}",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (observe, discriminate, _) = reveal_evidence(
            &typed_probe,
            &[(&exact_witness, RelationReason::OwnerNamedTest)],
        );
        assert_eq!(observe.state, StageState::Yes);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "the parseable-variant path keeps the pre-existing variant-bound credit"
        );

        let broad_witness = test_with_body_assertions(
            "try_parse_summary_fails_closed_on_malformed_source",
            "let result = try_parse_summary(\"@bad;\");",
            vec![oracle(
                "assert!(result.is_err());",
                OracleKind::BroadError,
                OracleStrength::Weak,
            )],
        );
        let (_, degraded, _) = reveal_evidence(
            &typed_probe,
            &[(&broad_witness, RelationReason::OwnerNamedTest)],
        );
        assert_eq!(
            degraded.state,
            StageState::Weak,
            "removing the variant pin must fail the typed path's credit"
        );
    }

    // RIPR-SPEC-0106 Control 1 (POSITIVE): exact variant assertion DOES match
    // the probe when the specific variant token is present.
    #[test]
    fn exact_variant_assertion_matches_matching_probe() {
        let exact_assertion = oracle(
            "assert_eq!(err, CalcError::Negative);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        );
        let (matched, has_token) = assertion_matches_probe_detail(
            &["CalcError".to_string(), "Negative".to_string()],
            &[],
            &[],
            Some("Negative"),
            &ProbeFamily::ErrorPath,
            &exact_assertion,
            2,
            None,
        );
        assert!(
            matched,
            "exact variant assertion must match the probe when variant token matches"
        );
        assert!(
            has_token,
            "matching variant assertion must set has_token_match"
        );
    }

    // #3700 callee-extraction pins: the converted callee is the final
    // top-level call segment before `.map_err(..)` — receiver qualification,
    // chaining, and turbofish must not misattribute it, and non-call shapes
    // fail closed to `None`.

    #[test]
    fn sibling_variant_assertion_does_not_confirm_return_value_error_construction() {
        let sibling_assertion = oracle(
            "assert_eq!(err, CalcError::Negative);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        );
        let (matched, has_token) = assertion_matches_probe_detail(
            &[
                "return".to_string(),
                "Err".to_string(),
                "CalcError".to_string(),
                "TooLarge".to_string(),
            ],
            &[],
            &[],
            Some("TooLarge"),
            &ProbeFamily::ReturnValue,
            &sibling_assertion,
            2,
            None,
        );
        assert!(
            matched,
            "the sibling test still observes near the changed behavior and stays associated"
        );
        assert!(
            !has_token,
            "a Negative pin must not confirm observation of a TooLarge construction"
        );
    }

    #[test]
    fn aligned_variant_assertion_confirms_return_value_error_construction() {
        let aligned_assertion = oracle(
            "assert_eq!(result.unwrap_err(), CalcError::TooLarge);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        );
        let (matched, has_token) = assertion_matches_probe_detail(
            &[
                "return".to_string(),
                "Err".to_string(),
                "CalcError".to_string(),
                "TooLarge".to_string(),
            ],
            &[],
            &[],
            Some("TooLarge"),
            &ProbeFamily::ReturnValue,
            &aligned_assertion,
            2,
            None,
        );
        assert!(matched);
        assert!(
            has_token,
            "an oracle pinning the constructed variant confirms observation"
        );
    }

    // XQFf: the error-construction variant guard must also cover
    // `FieldConstruction` probes — a probe whose field is an `Err(...)`
    // construction (`outcome: Err(CalcError::TooLarge)`) has no separate
    // `error_construction_variant` source, so without the guard a
    // sibling-variant oracle (`CalcError::Negative`) confirmed observation
    // through the shared `CalcError` qualifier token.
    #[test]
    fn sibling_variant_assertion_does_not_confirm_field_construction_error_construction() {
        let probe = probe(
            ProbeFamily::FieldConstruction,
            "outcome: Err(CalcError::TooLarge)",
        );
        let test = test_with_assertions(
            "negative_outcome_asserted",
            vec![oracle(
                "assert_eq!(err, CalcError::Negative);",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (observe, discriminate, related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(observe.state, StageState::Yes);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "the sibling Negative pin must not confirm the TooLarge field construction"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "sibling-variant oracle must leave field construction observation unverified: got `{}`",
            discriminate.summary
        );
        assert_eq!(related.len(), 1);
    }

    #[test]
    fn aligned_variant_assertion_confirms_field_construction_error_construction() {
        let probe = owned_probe(
            ProbeFamily::FieldConstruction,
            "outcome: Err(CalcError::TooLarge)",
            "build_outcome",
        );
        let test = test_with_assertions(
            "too_large_outcome_asserted",
            vec![oracle(
                "assert_eq!(build_outcome(), Outcome { outcome: Err(CalcError::TooLarge) });",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "an oracle pinning the constructed variant must keep the field seam exposed"
        );
    }

    // End-to-end: the sibling fixture shape (RIPR-SPEC-0106) keeps the
    // return_value finding's discrimination unconfirmed instead of crediting
    // the sibling oracle as a strong discriminator.
    #[test]
    fn sibling_variant_oracle_leaves_return_value_discrimination_unconfirmed() {
        let probe = probe(ProbeFamily::ReturnValue, "return Err(CalcError::TooLarge);");
        let test = test_with_assertions(
            "negative_input_rejects_with_negative_error",
            vec![oracle(
                "assert_eq!(err, CalcError::Negative);",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (observe, discriminate, related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(observe.state, StageState::Yes);
        assert_eq!(discriminate.state, StageState::Weak);
        assert!(
            discriminate
                .summary
                .contains("Discriminator unconfirmed: no assertion text references this probe's changed expression (observation_unverified)"),
            "sibling oracle must not credit strong discrimination; got: {}",
            discriminate.summary
        );
        assert_eq!(related.len(), 1);
    }

    #[test]
    fn discriminate_evidence_names_strength_and_oracle_kind() {
        let cases = [
            (
                OracleStrength::Strong,
                OracleKind::ExactErrorVariant,
                ProbeFamily::ErrorPath,
                StageState::Yes,
                "Strong oracle found: exact error variant assertion",
            ),
            (
                OracleStrength::Strong,
                OracleKind::WholeObjectEquality,
                ProbeFamily::ReturnValue,
                StageState::Yes,
                "Strong oracle found: whole-object equality assertion",
            ),
            (
                OracleStrength::Strong,
                OracleKind::ExactValue,
                ProbeFamily::ReturnValue,
                StageState::Yes,
                "Strong oracle found: exact value or pattern assertion",
            ),
            (
                OracleStrength::Medium,
                OracleKind::Snapshot,
                ProbeFamily::ReturnValue,
                StageState::Weak,
                "Medium oracle found: snapshot assertion observes the changed behavior",
            ),
            (
                OracleStrength::Medium,
                OracleKind::MockExpectation,
                ProbeFamily::SideEffect,
                StageState::Weak,
                "Medium oracle found: mock or expectation observes the changed behavior",
            ),
            (
                OracleStrength::Medium,
                OracleKind::ExactValue,
                ProbeFamily::ReturnValue,
                StageState::Weak,
                "Medium oracle found: property or partial structural assertion",
            ),
            (
                OracleStrength::Weak,
                OracleKind::BroadError,
                ProbeFamily::ErrorPath,
                StageState::Weak,
                "Only broad error oracle found; is_err() does not discriminate exact error variants",
            ),
            (
                OracleStrength::Weak,
                OracleKind::BroadError,
                ProbeFamily::ReturnValue,
                StageState::Weak,
                "Only broad error oracle found; it may not discriminate the changed behavior exactly",
            ),
            (
                OracleStrength::Weak,
                OracleKind::RelationalCheck,
                ProbeFamily::Predicate,
                StageState::Weak,
                "Only relational oracle found; it may not discriminate the changed value exactly",
            ),
            (
                OracleStrength::Weak,
                OracleKind::ExactValue,
                ProbeFamily::ReturnValue,
                StageState::Weak,
                "Only weak oracle found, such as a broad relational assertion or non-empty check",
            ),
            (
                OracleStrength::Smoke,
                OracleKind::SmokeOnly,
                ProbeFamily::ReturnValue,
                StageState::Weak,
                "Only smoke oracle found, such as unwrap/expect or execution without a discriminator",
            ),
            (
                OracleStrength::None,
                OracleKind::Unknown,
                ProbeFamily::ReturnValue,
                StageState::No,
                "No assertion found on related tests",
            ),
            (
                OracleStrength::Unknown,
                OracleKind::Unknown,
                ProbeFamily::ReturnValue,
                StageState::Unknown,
                "Assertions exist, but oracle strength is unknown",
            ),
        ];

        for (strength, kind, family, state, summary) in cases {
            let evidence = build_discriminate_evidence(&strength, &kind, &family, false, false);
            assert_eq!(evidence.state, state);
            assert_eq!(evidence.summary, summary);
        }
    }

    /// #9122 (an HTTP client dogfood case): an `assert!(matches!(.., Err(..)))` in a
    /// test related to the owner only by file location supplied "exact error
    /// variant assertion" as the oracle for a predicate it does not pin.
    #[test]
    fn proximity_only_error_variant_assertion_is_not_named_for_a_predicate() {
        let probe = owned_probe(
            ProbeFamily::Predicate,
            "should_remove_con_len",
            "parse_resp",
        );
        let exact_error = oracle(
            "assert!(matches!(parse_resp(Some(37)), Err(Parse::TooLarge)));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        );
        let test = test_with_assertions("max_header_size", vec![exact_error]);
        let (_, proximity, _) = reveal_evidence(&probe, &[(&test, RelationReason::SameTestFile)]);
        assert_eq!(proximity.state, StageState::Weak, "{proximity:?}");
        assert!(
            !proximity.summary.contains("error variant"),
            "proximity-linked assertion kind was named: {proximity:?}"
        );
        // Discriminating alternate: the same assertion reached by a call
        // keeps its kind-specific wording.
        let (_, called, _) = reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
        assert_eq!(called.state, StageState::Yes);
        assert_eq!(
            called.summary, "Strong oracle found: exact error variant assertion",
            "{called:?}"
        );
    }

    /// A file-only link is proximity: the summary names no assertion kind
    /// (a name-token-only link no longer credits at all, #9169).
    #[test]
    fn name_token_proximity_error_variant_assertion_names_no_kind_or_location() {
        let probe = probe(ProbeFamily::Predicate, "should_remove_con_len");
        let exact_error = oracle(
            "assert!(matches!(parse_resp(Some(37)), Err(Parse::TooLarge)));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        );
        let test = test_with_assertions("max_header_size", vec![exact_error]);
        let (_, proximity, _) = reveal_evidence(&probe, &[(&test, RelationReason::SameTestFile)]);
        assert_eq!(proximity.state, StageState::Weak, "{proximity:?}");
        assert_eq!(
            proximity.summary,
            "Discriminator uncredited: strongest oracle reaches only through same_test_file linkage without sink-level evidence (identity_unresolved)",
            "{proximity:?}"
        );
    }

    #[test]
    fn proximity_only_strong_oracle_names_no_kind() {
        for kind in [
            OracleKind::ExactErrorVariant,
            OracleKind::GuardedResultMatch,
        ] {
            let evidence = build_discriminate_evidence(
                &OracleStrength::Strong,
                &kind,
                &ProbeFamily::Predicate,
                false,
                true,
            );
            assert_eq!(evidence.state, StageState::Yes);
            assert_eq!(
                evidence.summary,
                "Strong oracle found: assertion kind not established (test linked by file, module or name proximity only)"
            );
        }
        // Discriminating negatives: an exact value keeps its wording under
        // proximity, and an error-path probe keeps the error-variant wording.
        let evidence = build_discriminate_evidence(
            &OracleStrength::Strong,
            &OracleKind::ExactValue,
            &ProbeFamily::Predicate,
            false,
            true,
        );
        assert_eq!(
            evidence.summary,
            "Strong oracle found: exact value or pattern assertion"
        );
        let evidence = build_discriminate_evidence(
            &OracleStrength::Strong,
            &OracleKind::ExactErrorVariant,
            &ProbeFamily::ErrorPath,
            false,
            true,
        );
        assert_eq!(
            evidence.summary,
            "Strong oracle found: exact error variant assertion"
        );
        // A call-linked assertion keeps its kind.
        let evidence = build_discriminate_evidence(
            &OracleStrength::Strong,
            &OracleKind::ExactErrorVariant,
            &ProbeFamily::ErrorPath,
            false,
            false,
        );
        assert_eq!(
            evidence.summary,
            "Strong oracle found: exact error variant assertion"
        );
        // Weaker strengths are unchanged by proximity.
        let evidence = build_discriminate_evidence(
            &OracleStrength::Weak,
            &OracleKind::RelationalCheck,
            &ProbeFamily::Predicate,
            false,
            true,
        );
        assert!(evidence.summary.starts_with("Only relational oracle found"));
    }

    #[test]
    fn oracle_family_matching_covers_family_specific_shapes() {
        assert!(oracle_matches_family(
            &ProbeFamily::ErrorPath,
            &oracle(
                "assert_matches!(result, Err(AuthError::RevokedToken));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::ErrorPath,
            &oracle(
                "assert!(result.is_err());",
                OracleKind::BroadError,
                OracleStrength::Weak
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::ErrorPath,
            &oracle(
                "assert!(matches!(result, Err(_)));",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::ErrorPath,
            &oracle(
                "assert_eq!(kind, Error::Denied);",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::SideEffect,
            &oracle(
                "mock.expect_send();",
                OracleKind::MockExpectation,
                OracleStrength::Medium
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::SideEffect,
            &oracle(
                "assert!(event.saved);",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::SideEffect,
            &oracle(
                "assert!(event.published);",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::FieldConstruction,
            &oracle(
                "assert_eq!(item.id, 3);",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(!oracle_matches_family(
            &ProbeFamily::FieldConstruction,
            &oracle(
                "assert!(3.14_f64 > 0.0_f64);",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        // #2904: a dot inside a string literal is not a field access.
        assert!(!oracle_matches_family(
            &ProbeFamily::FieldConstruction,
            &oracle(
                "assert_eq!(msg, \"error.timeout\");",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::FieldConstruction,
            &oracle(
                "assert_debug_snapshot!(item);",
                OracleKind::Snapshot,
                OracleStrength::Medium
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::Predicate,
            &oracle(
                "assert!(value >= 3);",
                OracleKind::RelationalCheck,
                OracleStrength::Weak
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::ReturnValue,
            &oracle(
                "assert_eq!(score(), 3);",
                OracleKind::ExactValue,
                OracleStrength::Strong
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::ReturnValue,
            &oracle(
                "score().unwrap();",
                OracleKind::SmokeOnly,
                OracleStrength::Smoke
            )
        ));
        assert!(!oracle_matches_family(
            &ProbeFamily::ReturnValue,
            &oracle(
                "assert_custom(score());",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::CallDeletion,
            &oracle(
                "assert!(sent);",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::CallDeletion,
            &oracle(
                "expect_send_called();",
                OracleKind::Unknown,
                OracleStrength::Unknown
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::CallDeletion,
            &oracle(
                "mock.expect_send();",
                OracleKind::MockExpectation,
                OracleStrength::Medium
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::MatchArm,
            &oracle(
                "assert_matches!(kind, Ready);",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong
            )
        ));
        assert!(oracle_matches_family(
            &ProbeFamily::MatchArm,
            &oracle(
                "assert_eq!(kind, Ready);",
                OracleKind::ExactValue,
                OracleStrength::Strong
            )
        ));
        assert!(!oracle_matches_family(
            &ProbeFamily::StaticUnknown,
            &oracle(
                "assert_eq!(value, 3);",
                OracleKind::ExactValue,
                OracleStrength::Strong
            )
        ));
    }

    #[test]
    fn pin_strength_gate_keeps_exact_pins_strong_and_defers_bool_pins_to_owner_pin() {
        // RIPR-SPEC-0231 decision 4: a weak exact oracle never pins.
        assert!(!pin_strength_admits(&oracle(
            "assert_ne!(f(), Foo { a: 1 })",
            OracleKind::WholeObjectEquality,
            OracleStrength::Weak,
        )));
        assert!(!pin_strength_admits(&oracle(
            "assert_eq!(f(), 1)",
            OracleKind::ExactValue,
            OracleStrength::Medium,
        )));
        assert!(pin_strength_admits(&oracle(
            "assert_eq!(f(), 1)",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )));
        // RIPR-SPEC-0197: the bool-owner `assert!` pin keeps its weak
        // relational kind; `owner_pin` decides whether it pins.
        assert!(pin_strength_admits(&oracle(
            "assert!(!gate(9))",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        )));
        // #6578: of the medium snapshots, only the inline and golden-file
        // expect-test comparisons the owner pin reads like `assert_eq!`.
        for text in [
            "expect![[\"w12\"]].assert_eq(&render(4));",
            "expect_file![\"w.txt\"].assert_eq(&render(4));",
        ] {
            assert!(
                pin_strength_admits(&oracle(text, OracleKind::Snapshot, OracleStrength::Medium)),
                "{text}"
            );
        }
        for text in [
            "insta::assert_snapshot!(render(4));",
            "expect![[\"w12\"]].assert_debug_eq(&render(4));",
            "expect_file![\"w.txt\"].assert_debug_eq(&render(4));",
        ] {
            assert!(
                !pin_strength_admits(&oracle(text, OracleKind::Snapshot, OracleStrength::Medium)),
                "{text}"
            );
        }
    }

    #[test]
    fn probe_relative_oracle_strength_preserves_family_overrides() {
        let cases = [
            (
                ProbeFamily::ErrorPath,
                oracle("exact", OracleKind::ExactErrorVariant, OracleStrength::Weak),
                OracleStrength::Weak,
            ),
            (
                ProbeFamily::ErrorPath,
                oracle(
                    "exact",
                    OracleKind::ExactErrorVariant,
                    OracleStrength::Medium,
                ),
                OracleStrength::Medium,
            ),
            (
                ProbeFamily::ErrorPath,
                oracle("broad", OracleKind::BroadError, OracleStrength::Weak),
                OracleStrength::Weak,
            ),
            (
                ProbeFamily::ErrorPath,
                oracle("smoke", OracleKind::SmokeOnly, OracleStrength::Strong),
                OracleStrength::Smoke,
            ),
            (
                ProbeFamily::ErrorPath,
                oracle("snapshot", OracleKind::Snapshot, OracleStrength::Medium),
                OracleStrength::Medium,
            ),
            (
                ProbeFamily::ReturnValue,
                oracle("exact", OracleKind::ExactValue, OracleStrength::Weak),
                OracleStrength::Weak,
            ),
            (
                ProbeFamily::ReturnValue,
                oracle("exact", OracleKind::ExactValue, OracleStrength::Medium),
                OracleStrength::Medium,
            ),
            (
                ProbeFamily::Predicate,
                oracle("snapshot", OracleKind::Snapshot, OracleStrength::Medium),
                OracleStrength::Medium,
            ),
            (
                ProbeFamily::FieldConstruction,
                oracle("smoke", OracleKind::SmokeOnly, OracleStrength::Strong),
                OracleStrength::Smoke,
            ),
            (
                ProbeFamily::MatchArm,
                oracle("unknown", OracleKind::Unknown, OracleStrength::Strong),
                OracleStrength::Unknown,
            ),
            (
                ProbeFamily::SideEffect,
                oracle("mock", OracleKind::MockExpectation, OracleStrength::Medium),
                OracleStrength::Medium,
            ),
            (
                ProbeFamily::SideEffect,
                oracle(
                    "exact",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Weak,
                ),
                OracleStrength::Weak,
            ),
            (
                ProbeFamily::CallDeletion,
                oracle("rel", OracleKind::RelationalCheck, OracleStrength::Weak),
                OracleStrength::Weak,
            ),
            (
                ProbeFamily::CallDeletion,
                oracle("smoke", OracleKind::SmokeOnly, OracleStrength::Strong),
                OracleStrength::Smoke,
            ),
            (
                ProbeFamily::SideEffect,
                oracle(
                    "exact_error",
                    OracleKind::ExactErrorVariant,
                    OracleStrength::Strong,
                ),
                OracleStrength::Medium,
            ),
            (
                ProbeFamily::SideEffect,
                oracle("snapshot", OracleKind::Snapshot, OracleStrength::Weak),
                OracleStrength::Weak,
            ),
            (
                ProbeFamily::SideEffect,
                oracle("unknown", OracleKind::Unknown, OracleStrength::Strong),
                OracleStrength::Unknown,
            ),
            (
                ProbeFamily::StaticUnknown,
                oracle("exact", OracleKind::ExactValue, OracleStrength::Strong),
                OracleStrength::Unknown,
            ),
        ];

        for (family, assertion, expected) in cases {
            assert_eq!(
                probe_relative_oracle_strength(&family, &assertion),
                expected
            );
        }
    }

    /// RIPR-SPEC-0231 rule 1 (#6670 review): the classifier keeps
    /// `assert_ne!(build(), Config { retries: 9 })` at
    /// `whole_object_equality` / weak, and the family override that gives
    /// that kind strong credit for equality must not lift the inequality.
    #[test]
    fn probe_relative_oracle_strength_never_promotes_an_inequality() {
        let fact = |text: &str| {
            let classification = crate::analysis::rust_index::classify_assertion(text);
            oracle(text, classification.kind, classification.strength)
        };
        let inequality = fact("assert_ne!(build(), Config { retries: 9 });");
        let debug_inequality = fact("debug_assert_ne!(build(), Config { retries: 9 });");
        let equality = fact("assert_eq!(build(), Config { retries: 9 });");
        assert_eq!(inequality.kind, OracleKind::WholeObjectEquality);
        assert_eq!(inequality.strength, OracleStrength::Weak);
        assert_eq!(debug_inequality.kind, OracleKind::WholeObjectEquality);
        assert_eq!(debug_inequality.strength, OracleStrength::Weak);
        assert_eq!(equality.kind, OracleKind::WholeObjectEquality);
        assert_eq!(equality.strength, OracleStrength::Strong);
        for family in [
            ProbeFamily::ReturnValue,
            ProbeFamily::Predicate,
            ProbeFamily::FieldConstruction,
            ProbeFamily::SideEffect,
        ] {
            assert_eq!(
                probe_relative_oracle_strength(&family, &inequality),
                OracleStrength::Weak,
                "{family:?} lifted an inequality"
            );
            assert_eq!(
                probe_relative_oracle_strength(&family, &debug_inequality),
                OracleStrength::Weak,
                "{family:?} lifted a debug inequality"
            );
            assert_eq!(
                probe_relative_oracle_strength(&family, &equality),
                OracleStrength::Strong,
                "{family:?} lost equality's strong credit"
            );
        }
        // A family override may still lower an inequality.
        let smoke = oracle(
            "assert_ne!(run(), Config { retries: 9 });",
            OracleKind::SmokeOnly,
            OracleStrength::Weak,
        );
        assert_eq!(
            probe_relative_oracle_strength(&ProbeFamily::ReturnValue, &smoke),
            OracleStrength::Smoke
        );
    }

    fn owned_probe(family: ProbeFamily, expression: &str, owner: &str) -> Probe {
        Probe {
            owner: Some(SymbolId(format!("src/lib.rs::{owner}"))),
            ..probe(family, expression)
        }
    }

    fn probe(family: ProbeFamily, expression: &str) -> Probe {
        Probe {
            before_condition: None,
            id: ProbeId("probe:test".to_string()),
            location: SourceLocation::new("src/lib.rs", 1, 1),
            owner: None,
            family,
            delta: DeltaKind::Value,
            before: None,
            after: None,
            expression: expression.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        }
    }

    fn test_with_assertions(name: &str, assertions: Vec<OracleFact>) -> TestSummary {
        TestSummary {
            name: name.to_string(),
            file: PathBuf::from("tests/value.rs"),
            start_line: 1,
            end_line: 3,
            body: "score();".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions,
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    /// #3700: a witness whose body binds the seam's callee (the shape the
    /// wrapper-establishment rule keys on), with no captured call facts — the
    /// lexical fallback in `body_contains_owner_call` must carry the binding.
    fn test_with_body_assertions(
        name: &str,
        body: &str,
        assertions: Vec<OracleFact>,
    ) -> TestSummary {
        TestSummary {
            body: body.into(),
            ..test_with_assertions(name, assertions)
        }
    }

    fn oracle(text: &str, kind: OracleKind, strength: OracleStrength) -> OracleFact {
        OracleFact {
            line: 2,
            text: text.to_string(),
            kind,
            strength,
            observed_tokens: extract_identifier_tokens(text),
            ok_value_observed: None,
        }
    }

    /// A guarded Result-match oracle fact with an explicit Ok-arm
    /// observation decision, mirroring what the extraction-side scanner
    /// threads into the fact (#3731 observation authority).
    fn guarded_oracle(text: &str, strength: OracleStrength, ok_value_observed: bool) -> OracleFact {
        OracleFact {
            line: 2,
            text: text.to_string(),
            kind: OracleKind::GuardedResultMatch,
            strength,
            observed_tokens: extract_identifier_tokens(text),
            ok_value_observed: Some(ok_value_observed),
        }
    }

    /// Reveal for one direct-call test, with the RIPR-SPEC-0228 assigned-field
    /// read answer under the test's control (#14407).
    fn reveal_with_assigned_field_read(
        probe: &Probe,
        test: &TestSummary,
        reason: RelationReason,
        assigned_field_observed: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    ) -> (StageEvidence, StageEvidence) {
        let (observe, discriminate, _, _) = reveal_evidence_with_expression(
            probe,
            &probe.expression,
            &[(test, reason)],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                primitive_bool_projected_result_identity: &|_, _| false,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: false,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        (observe, discriminate)
    }

    /// #14407: `self.n = 1` read back as `c.n` after `c.reset()`. The field
    /// name is too short to be a token match, so before the shared
    /// RIPR-SPEC-0228 read rule was consulted the exact oracle stayed
    /// `observation_unverified`.
    #[test]
    fn an_exact_read_of_the_assigned_field_confirms_a_short_field_write() {
        let probe = owned_probe(
            ProbeFamily::FieldConstruction,
            "self.n = 1",
            "impl Counter::reset",
        );
        let test = test_with_body_assertions(
            "reference",
            "fn reference() {\n    let mut c = probe::Counter { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);\n}",
            vec![oracle(
                "assert_eq!(c.n, 1);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (observe, discriminate) = reveal_with_assigned_field_read(
            &probe,
            &test,
            RelationReason::DirectOwnerCall,
            &|_, _| true,
        );
        assert_eq!(observe.state, StageState::Yes, "{observe:?}");
        assert_eq!(discriminate.state, StageState::Yes, "{discriminate:?}");

        // The rule refusing (another binding, another field, a rewrite, a
        // default-like value) leaves the same oracle unconfirmed.
        let (_, refused) = reveal_with_assigned_field_read(
            &probe,
            &test,
            RelationReason::DirectOwnerCall,
            &|_, _| false,
        );
        assert_ne!(refused.state, StageState::Yes, "{refused:?}");
        assert!(
            refused.summary.contains("observation_unverified"),
            "{refused:?}"
        );

        // A name-only relation supplies no oracle, whatever the read rule says.
        let (_, name_only) = reveal_with_assigned_field_read(
            &probe,
            &test,
            RelationReason::WeakTokenSubstring,
            &|_, _| true,
        );
        assert_ne!(name_only.state, StageState::Yes, "{name_only:?}");

        // A `#[should_panic]` test passes when the values differ.
        let panicking = TestSummary {
            attrs: crate::analysis::facts::SharedFactSlice::from(vec![
                "#[should_panic]".to_string(),
            ]),
            ..test.clone()
        };
        let (_, panics) = reveal_with_assigned_field_read(
            &probe,
            &panicking,
            RelationReason::DirectOwnerCall,
            &|_, _| true,
        );
        assert_ne!(panics.state, StageState::Yes, "{panics:?}");
    }

    // --- #3709 producer-owned guarded Result match ---

    /// A guarded Result match whose scrutinee directly calls the probe's
    /// owner confirms observation even with zero changed-line token overlap.
    #[test]
    fn guarded_result_match_on_owner_confirms_observation_without_token_overlap() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            "expect_response",
        );
        let test = test_with_assertions(
            "validates_ready_response",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let (observe, discriminate, related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(observe.state, StageState::Yes);
        assert_eq!(discriminate.state, StageState::Yes, "{discriminate:?}");
        assert!(
            discriminate
                .summary
                .contains("guarded Result match over the changed owner's result"),
            "{discriminate:?}"
        );
        assert_eq!(related.len(), 1);
        assert_eq!(related[0].oracle_kind, OracleKind::GuardedResultMatch);
    }

    /// The same oracle against a probe owned by a different function never
    /// confirms observation: the binding is same-entity by name.
    #[test]
    fn guarded_result_match_on_wrong_owner_stays_unverified() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            "expect_response",
        );
        let test = test_with_assertions(
            "guards_a_different_helper",
            vec![guarded_oracle(
                "match other_helper(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let (_, discriminate, related) =
            reveal_evidence(&probe, &[(&test, RelationReason::SameTestFile)]);

        assert_eq!(discriminate.state, StageState::Weak, "{discriminate:?}");
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "wrong owner must not confirm: {discriminate:?}"
        );
        assert_eq!(related.len(), 1, "association is via single-assertion only");
    }

    /// A medium (type-pin) guarded match confirms observation but keeps the
    /// seam below exposed: the error type is pinned, the variant is not.
    #[test]
    fn guarded_result_match_type_pin_keeps_discriminate_weak() {
        let probe = owned_probe(
            ProbeFamily::ErrorPath,
            "return Err(Box::new(ParseError::InvalidData { .. }));",
            "expect_response",
        );
        let test = test_with_assertions(
            "checks_error_type",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => .downcast_ref::<ParseError> }",
                OracleStrength::Medium,
                true,
            )],
        );
        let (observe, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(observe.state, StageState::Yes);
        assert_eq!(discriminate.state, StageState::Weak, "{discriminate:?}");
        assert!(
            !matches!(discriminate.state, StageState::Yes),
            "a type-only pin must not read exposed"
        );
    }

    /// Effect families never take the producer-owned path: a changed call or
    /// effect inside the owner need not flow through the matched result.
    #[test]
    fn guarded_result_match_does_not_credit_effect_families() {
        let probe = owned_probe(
            ProbeFamily::SideEffect,
            "audit_log.append(event);",
            "expect_response",
        );
        let test = test_with_assertions(
            "guards_result",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_ne!(
            discriminate.state,
            StageState::Yes,
            "effect families keep their own observers: {discriminate:?}"
        );
    }

    /// #3731 review: a guarded match pinning a SIBLING variant does not
    /// confirm a probe whose changed expression constructs the exact
    /// variant — the shared enum-qualifier token is not a specificity
    /// signal, so the seam stays weakly exposed with an unverified
    /// observation.
    #[test]
    fn guarded_result_match_sibling_variant_does_not_confirm() {
        let probe = owned_probe(
            ProbeFamily::ErrorPath,
            "return Err(ParseError::InvalidData);",
            "expect_response",
        );
        let test = test_with_assertions(
            "pins_a_sibling_variant",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::UnexpectedEof }",
                OracleStrength::Strong,
                true,
            )],
        );
        let (observe, discriminate, related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(observe.state, StageState::Yes, "the guard still observes");
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "a sibling-variant guard must not read exposed: {discriminate:?}"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "the sibling variant leaves observation unverified: {discriminate:?}"
        );
        assert_eq!(
            related.len(),
            1,
            "association survives; confirmation does not"
        );
    }

    /// Positive control for the sibling gate: the SAME guarded match
    /// pinning the exact changed variant does confirm, through the
    /// variant-gated owner binding.
    #[test]
    fn guarded_result_match_exact_variant_on_owner_confirms() {
        let probe = owned_probe(
            ProbeFamily::ErrorPath,
            "return Err(ParseError::InvalidData);",
            "expect_response",
        );
        let test = test_with_assertions(
            "pins_the_exact_variant",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
                OracleStrength::Strong,
                true,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "the exact-variant guard must confirm: {discriminate:?}"
        );
    }

    /// #3731 review: a qualified scrutinee sharing the owner's bare name
    /// (`other_crate::expect_response`) never confirms the local owner —
    /// reveal cannot resolve the qualified path's identity, so the
    /// observation stays unverified.
    #[test]
    fn guarded_result_match_on_qualified_scrutinee_stays_unverified() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            "expect_response",
        );
        let test = test_with_assertions(
            "guards_a_qualified_same_named_callee",
            vec![guarded_oracle(
                "match other_crate::expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::SameTestFile)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "a qualified scrutinee must not bind the owner: {discriminate:?}"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "the qualified-path observation stays unverified: {discriminate:?}"
        );
    }

    // --- #3731 observation authority (RIPR-SPEC-0175): Ok-arm observation ---

    /// A return-value probe whose changed value is the SUCCESS payload is
    /// not confirmed by a guarded-routing match with no Ok arm: the success
    /// value flows into a trivial catch-all, so the test never observes a
    /// change to it and the fact reports `ok_value_observed: Some(false)`.
    #[test]
    fn return_value_probe_routing_form_without_ok_arm_stays_unconfirmed() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "Ok(build_response(expected_id, trimmed.trim()))",
            "expect_response",
        );
        let test = test_with_assertions(
            "routes_the_result",
            vec![guarded_oracle(
                "match expect_response(..) { Err(..) => ParseError::InvalidData, _ => .. }",
                OracleStrength::Strong,
                false,
            )],
        );
        let (_, discriminate, related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "a routing form never observes the Ok payload: {discriminate:?}"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "the unobserved success value stays unverified: {discriminate:?}"
        );
        assert_eq!(
            related.len(),
            1,
            "association survives; confirmation does not"
        );
    }

    /// A payload-ignoring Ok arm (`Ok(_) => {}`) does not confirm a
    /// success-payload return-value probe either: the synthesized text
    /// keeps its `Ok(..) => ..` template (output-contract stability), so
    /// the unobserving decision rides the fact's `ok_value_observed`.
    #[test]
    fn return_value_probe_payload_ignoring_ok_arm_stays_unconfirmed() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "Ok(build_response(expected_id, trimmed.trim()))",
            "expect_response",
        );
        let test = test_with_assertions(
            "ignores_the_payload",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
                OracleStrength::Strong,
                false,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "an Ok arm that ignores the payload never discriminates it: {discriminate:?}"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "the ignored payload stays unverified: {discriminate:?}"
        );
    }

    /// Positive control: the same probe against an OBSERVING Ok arm
    /// (`Ok(v) => assert_eq!(v, 3)`) confirms through the producer-owned
    /// binding — the fact reports `ok_value_observed: Some(true)`.
    #[test]
    fn return_value_probe_observing_ok_arm_confirms() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "Ok(build_response(expected_id, trimmed.trim()))",
            "expect_response",
        );
        let test = test_with_assertions(
            "asserts_the_payload",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
                OracleStrength::Strong,
                true,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "an observing Ok arm discriminates the success payload: {discriminate:?}"
        );
    }

    /// ErrorPath probes keep the existing behavior: the Err guard is the
    /// discriminator there, so a non-observing Ok arm never blocks the
    /// variant-gated confirmation.
    #[test]
    fn error_path_probe_is_independent_of_ok_arm_observation() {
        let probe = owned_probe(
            ProbeFamily::ErrorPath,
            "return Err(ParseError::InvalidData);",
            "expect_response",
        );
        let test = test_with_assertions(
            "pins_the_error_variant",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
                OracleStrength::Strong,
                false,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "the Err guard discriminates regardless of the Ok arm: {discriminate:?}"
        );
    }

    /// A return-value probe on an exact Err CONSTRUCTION also keeps the
    /// Err-guard discriminator (the pin names the changed variant): the
    /// Ok-arm observation requirement applies only to success-payload
    /// probes — the shape the guarded-routing positive fixture pins.
    #[test]
    fn return_value_probe_on_err_construction_is_independent_of_ok_arm_observation() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "return Err(ParseError::InvalidData);",
            "expect_response",
        );
        let test = test_with_assertions(
            "routes_the_error",
            vec![guarded_oracle(
                "match expect_response(..) { Err(..) => ParseError::InvalidData, _ => .. }",
                OracleStrength::Strong,
                false,
            )],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "the exact-variant pin discriminates the Err construction: {discriminate:?}"
        );
    }

    // --- #3731 review round 4 (F11): foreign same-name import defeat ---

    /// The related test's file importing the owner callee's bare name from
    /// a FOREIGN path (`use other_crate::expect_response;`) makes the bare
    /// scrutinee binding ambiguous — the owner confirmation is refused and
    /// the observation stays unverified.
    #[test]
    fn foreign_same_name_import_defeats_owner_confirmation() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            "expect_response",
        );
        let test = test_with_assertions(
            "guards_an_imported_same_named_callee",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let test_source = "use other_crate::expect_response;\n";
        let crate_names = std::collections::BTreeSet::new();
        let (_, discriminate, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_test, callee| file_imports_foreign_callee_name(test_source, callee, &crate_names),
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "a foreign same-name import must defeat the owner binding: {discriminate:?}"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "the ambiguous binding leaves observation unverified: {discriminate:?}"
        );
    }

    /// Positive control: the same harness WITHOUT the import confirms —
    /// and an OWN-CRATE import (the normal integration-test binding) does
    /// not defeat, because it binds the owner's own export.
    #[test]
    fn no_import_or_own_crate_import_keeps_owner_confirmation() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            "expect_response",
        );
        let test = test_with_assertions(
            "guards_the_owner_directly",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let without_import = "";
        let own_crate_import = "use guarded_result_match::{ParseError, expect_response};\n";
        let own_crate_names: std::collections::BTreeSet<String> = ["guarded_result_match"]
            .into_iter()
            .map(str::to_string)
            .collect();

        let (_, discriminate, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, callee| file_imports_foreign_callee_name(without_import, callee, &own_crate_names),
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "no import means no ambiguity: {discriminate:?}"
        );

        let (_, own_crate, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, callee| {
                file_imports_foreign_callee_name(own_crate_import, callee, &own_crate_names)
            },
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_eq!(
            own_crate.state,
            StageState::Yes,
            "an own-crate import binds the owner's own export and must not defeat: {own_crate:?}"
        );
    }

    /// An aliased foreign import (`use other_crate::expect_response as
    /// respond;`) binds the ALIAS, not the bare name, so the bare
    /// scrutinee is unambiguous and the confirmation stands.
    #[test]
    fn aliased_foreign_import_does_not_defeat_owner_confirmation() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            "expect_response",
        );
        let test = test_with_assertions(
            "guards_the_owner_with_an_unrelated_alias_import",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let aliased_import = "use other_crate::expect_response as respond;\n";
        let crate_names = std::collections::BTreeSet::new();
        let (_, discriminate, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, callee| file_imports_foreign_callee_name(aliased_import, callee, &crate_names),
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "an aliased import binds the alias, not the bare name: {discriminate:?}"
        );
    }

    /// F22 (#3731 review): a foreign import NESTED inside a test module —
    /// the historical `mod tests { use other_crate::expect_response; .. }`
    /// harness shape — defeats the owner confirmation too. Pre-fix the
    /// scan read file-level `use` statements only, so the nested import
    /// bypassed the defeat.
    #[test]
    fn nested_module_foreign_import_defeats_owner_confirmation() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            "expect_response",
        );
        let test = test_with_assertions(
            "guards_an_imported_same_named_callee_from_a_test_module",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let test_source = "mod tests {\n    use other_crate::expect_response;\n\n    #[test]\n    fn guards_the_result() {}\n}\n";
        let crate_names = std::collections::BTreeSet::new();
        let (_, discriminate, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_test, callee| file_imports_foreign_callee_name(test_source, callee, &crate_names),
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "a module-nested foreign same-name import must defeat the owner binding: {discriminate:?}"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "the ambiguous binding leaves observation unverified: {discriminate:?}"
        );
    }

    /// F22 direct-scan controls on the same function: a nested import is
    /// found at any depth, a function-local import counts, and text
    /// without the keyword does not.
    #[test]
    fn foreign_callee_import_scan_covers_nested_and_local_use_declarations() {
        let crate_names = std::collections::BTreeSet::new();
        let nested = "mod tests {\n    use other_crate::expect_response;\n}\n";
        assert!(
            file_imports_foreign_callee_name(nested, "expect_response", &crate_names),
            "a module-nested foreign import must defeat"
        );
        let brace_list = "mod tests {\n    use other_crate::{setup, expect_response};\n}\n";
        assert!(
            file_imports_foreign_callee_name(brace_list, "expect_response", &crate_names),
            "a module-nested brace-list import must defeat"
        );
        let function_local = "fn t() {\n    use other_crate::expect_response;\n}\n";
        assert!(
            file_imports_foreign_callee_name(function_local, "expect_response", &crate_names),
            "a function-local foreign import must defeat"
        );
        let own_path = "mod tests {\n    use crate::expect_response;\n}\n";
        assert!(
            !file_imports_foreign_callee_name(own_path, "expect_response", &crate_names),
            "an own-crate nested import binds the owner and must not defeat"
        );
    }

    /// The run-scoped memo answers every (file, callee) query exactly as a
    /// fresh scan of that file does, on the first (scanning) query and on
    /// every later (cached) one, so sharing it across probes cannot change
    /// a defeat.
    #[test]
    fn shared_file_use_statements_match_a_fresh_scan_for_every_callee() {
        let crate_names: std::collections::BTreeSet<String> =
            ["own_crate"].into_iter().map(str::to_string).collect();
        let files = [
            (
                "tests/foreign.rs",
                "// use comment_crate::setup;\nuse other_crate::{setup, expect_response};\n",
            ),
            (
                "tests/own.rs",
                "use own_crate::expect_response;\nfn t() {\n    use other_crate::teardown;\n}\n",
            ),
            (
                "tests/none.rs",
                "fn t() {\n    let text = \"use other_crate::expect_response;\";\n}\n",
            ),
        ];
        let callees = ["expect_response", "setup", "teardown", "absent", ""];
        let memo = FileUseStatements::default();
        for round in 0..2 {
            for (file, source) in files {
                for callee in callees {
                    assert_eq!(
                        memo.imports_foreign_callee_name(
                            std::path::Path::new(file),
                            source,
                            callee,
                            &crate_names,
                        ),
                        file_imports_foreign_callee_name(source, callee, &crate_names),
                        "round {round}: {file} / {callee:?}"
                    );
                }
            }
        }
        // The fixture exercises both answers, so agreement is not vacuous.
        assert!(memo.imports_foreign_callee_name(
            std::path::Path::new("tests/foreign.rs"),
            files[0].1,
            "setup",
            &crate_names,
        ));
        assert!(!memo.imports_foreign_callee_name(
            std::path::Path::new("tests/own.rs"),
            files[1].1,
            "expect_response",
            &crate_names,
        ));
    }

    /// F23 (#3731 review): the analyzed crate's own names include the
    /// `[lib]` target name, and hyphenated package names normalize to
    /// underscores in crate identifiers — an import through the
    /// underscore form of a hyphenated package name binds the owner's own
    /// export and must NOT defeat, while a foreign first segment still
    /// does.
    #[test]
    fn own_lib_target_and_hyphen_normalized_names_do_not_defeat() {
        // Package `foo-bar` (hyphenated) whose lib target is `foo_bar`:
        // the integration-test binding `use foo_bar::expect_response;` is
        // the owner's own export on both spellings.
        let hyphenated_and_lib_names: std::collections::BTreeSet<String> = ["foo-bar", "foo_bar"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let import = "use foo_bar::expect_response;\n";
        assert!(
            !file_imports_foreign_callee_name(import, "expect_response", &hyphenated_and_lib_names),
            "an import through the crate's own lib-target name must not defeat"
        );
        // The normalization direction too: a raw hyphenated manifest name
        // admits its underscore crate identifier.
        let hyphenated_only: std::collections::BTreeSet<String> =
            ["foo-bar"].into_iter().map(str::to_string).collect();
        assert!(
            !file_imports_foreign_callee_name(import, "expect_response", &hyphenated_only),
            "a hyphenated own package name must admit its underscore identifier"
        );
        // A foreign first segment still defeats.
        let foreign_names: std::collections::BTreeSet<String> = ["unrelated_crate"]
            .into_iter()
            .map(str::to_string)
            .collect();
        assert!(
            file_imports_foreign_callee_name(import, "expect_response", &foreign_names),
            "a foreign first segment must still defeat"
        );
    }

    /// #7985: the shared gate (also read by the owner-pin callers) treats a
    /// macro that may define the name as a rebind; an unrelated macro is not.
    #[test]
    fn foreign_glob_defeats_bare_callee_without_own_import() {
        let demo: std::collections::BTreeSet<String> =
            ["demo"].into_iter().map(str::to_string).collect();
        let glob = "use foreign_parser::*;\n";
        assert!(file_foreign_glob_defeats_bare_callee_name(
            glob,
            "parse_num",
            &demo
        ));
        let named = "use foreign_parser::parse_num;\n";
        assert!(!file_foreign_glob_defeats_bare_callee_name(
            named,
            "parse_num",
            &demo
        ));
        let own = "use foreign_parser::*;\nuse demo::parse_num;\n";
        assert!(!file_foreign_glob_defeats_bare_callee_name(
            own,
            "parse_num",
            &demo
        ));
        let own_glob = "use demo::*;\n";
        assert!(!file_foreign_glob_defeats_bare_callee_name(
            own_glob,
            "parse_num",
            &demo
        ));
        let renamed = "use foreign_parser::*;\nuse demo::parse_num as original;\n";
        assert!(file_foreign_glob_defeats_bare_callee_name(
            renamed,
            "parse_num",
            &demo
        ));
    }

    #[test]
    fn macro_defined_same_name_is_a_foreign_rebind_for_every_gate_caller() {
        let crate_names = std::collections::BTreeSet::new();
        let defines = "macro_rules! fake {\n    () => { fn expect_response() {} };\n}\nfake!();\n";
        assert!(file_imports_foreign_callee_name(
            defines,
            "expect_response",
            &crate_names
        ));
        let unrelated = defines.replace("fn expect_response", "fn other_name");
        assert!(!file_imports_foreign_callee_name(
            &unrelated,
            "expect_response",
            &crate_names
        ));
    }

    /// #3731 review (G1): the cross-package same-name defeat threads
    /// through the same per-test path as the import defeat — when the
    /// test's own package defines the callee's name while the changed
    /// owner lives in another package, the bare binding is ambiguous and
    /// the confirmation is refused; without the defeat it stands.
    #[test]
    fn cross_package_same_name_defeat_blocks_owner_confirmation() {
        let probe = owned_probe(
            ProbeFamily::ReturnValue,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            "expect_response",
        );
        let test = test_with_assertions(
            "guards_a_same_named_local_function",
            vec![guarded_oracle(
                "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
                OracleStrength::Strong,
                true,
            )],
        );
        let (_, defeated, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, _| false,
            &|_, _| true,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_eq!(
            defeated.state,
            StageState::Weak,
            "a same-named function in the test's own package must defeat the \
             bare binding: {defeated:?}"
        );
        assert!(
            defeated.summary.contains("observation_unverified"),
            "the ambiguous binding leaves observation unverified: {defeated:?}"
        );

        let (_, confirmed, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_eq!(
            confirmed.state,
            StageState::Yes,
            "without a same-named local definition the confirmation stands: {confirmed:?}"
        );
    }

    // --- RIPR-SPEC-0093 arm-blind downgrade ---

    /// A MatchArm probe whose expression has no extractable tokens (e.g. `None`
    /// is filtered) and whose single related test has an ExactValue oracle for a
    /// DIFFERENT arm must emit weakly_exposed with observation_unverified.
    #[test]
    fn match_arm_probe_without_token_match_downgrades_discriminate_to_weak() {
        // probe expression "None => 0," — None is filtered, 0 is not alpha
        let probe = probe(ProbeFamily::MatchArm, "None => 0,");
        let test = test_with_assertions(
            "some_arm_returns_incremented_value",
            vec![oracle(
                "assert_eq!(reason(Some(5)), 6);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(observe.state, StageState::Yes, "observe must still fire");
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "discriminate must be downgraded to Weak (observation_unverified)"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "summary must name the reason: got `{}`",
            discriminate.summary
        );
    }

    /// RIPR-SPEC-0040 builder override (#6613): the related test and its
    /// assertion for the retry builder shapes, with the assertion on body
    /// line 2 (file line 3).
    fn builder_override_test(statement: &str, assertion: &str) -> TestSummary {
        test_with_body_assertions(
            "override_sets_attempts",
            &format!("fn override_sets_attempts() {{\n    {statement}\n    {assertion}\n}}"),
            vec![OracleFact {
                line: 3,
                ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
            }],
        )
    }

    fn builder_reveal_evidence(
        probe: &Probe,
        related: &[(&TestSummary, RelationReason)],
    ) -> (StageEvidence, StageEvidence, Vec<RelatedTest>) {
        let source = "#[derive(Clone)] pub struct RetryBuilder { attempts: u32, delay_ms: u64 }
impl RetryBuilder { pub fn new()->Self { Self { attempts: 4, delay_ms: 100 } } pub fn build(self)->Self { self } pub fn attempts(mut self, n:u32)->Self { self.attempts=n; self } pub fn delay_ms(mut self,n:u64)->Self { self.delay_ms=n; self } pub fn with_attempts(&self,n:u32)->Self { Self { attempts:n, ..self.clone() } } pub fn with_other(self,_other:Self)->Self { self } }";
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::rust_index::summarize_file(path.clone(), source.to_string());
        let mut index = crate::analysis::rust_index::RustIndex::default();
        index.extend_functions(facts.functions.iter().cloned());
        index.insert_file_only(path, facts);
        index.package_names.insert("fixture".to_string());
        for (test, _) in related {
            let source = format!("use fixture::RetryBuilder; {}", test.body);
            let facts = crate::analysis::rust_index::summarize_file(test.file.clone(), source);
            index.insert_file_only(test.file.clone(), facts);
        }
        // Both fixture files are complete independent crate roots; there are
        // no module/include edges. Supply the same closed execution-context
        // premise as the owner-pin fixtures, rather than bypassing admission.
        index.execution_module_parents = Some(Default::default());
        let syntax = crate::analysis::classify::OwnerPinSyntax::default();
        let expansion_memo = crate::analysis::classify::ImplicitExpansionMemo::default();
        let expansion =
            crate::analysis::classify::ImplicitExpansionContext::new(&index, &expansion_memo);
        reveal_evidence_with_value_identity(probe, related, &|test, assertion| {
            crate::analysis::classify::builder_override::owner_field_read_identity(
                probe, &index, test, assertion, &syntax, &expansion,
            )
        })
    }

    fn builder_override_probe(family: ProbeFamily, expression: &str) -> Probe {
        Probe {
            owner: Some(SymbolId("src/lib.rs::impl RetryBuilder::new".to_string())),
            ..probe(family, expression)
        }
    }

    /// RIPR-SPEC-0040 builder override (#6613): a struct literal, or one of
    /// its field initializers, whose only confirming token is a field the
    /// test overwrites on the owner's result (`.attempts(5)`) before reading
    /// it does not reach the assertion, so the exact-value oracle cannot
    /// read `exposed`.
    #[test]
    fn struct_literal_field_overridden_by_test_is_unverified() {
        let test = builder_override_test(
            "let retry = RetryBuilder::new().attempts(5).build();",
            "assert_eq!(retry.attempts, 5);",
        );
        for probe in [
            builder_override_probe(
                ProbeFamily::ReturnValue,
                "RetryBuilder { attempts: 4, delay_ms: 100 }",
            ),
            builder_override_probe(ProbeFamily::FieldConstruction, "attempts: 4"),
        ] {
            let (observe, discriminate, _related) =
                builder_reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
            assert_eq!(observe.state, StageState::Yes, "{}", probe.expression);
            assert_eq!(discriminate.state, StageState::Weak, "{}", probe.expression);
            assert_eq!(discriminate.summary, BUILDER_OVERRIDE_UNOBSERVED_SUMMARY);
            assert!(discriminate.summary.contains("(observation_unverified)"));
        }
    }

    /// #10916: the diff moved one initializer of a returned struct literal.
    /// An assertion on an untouched field (`url`, `retries`) observes nothing
    /// the diff changed, so it cannot confirm the literal; one on the changed
    /// field still can.
    #[test]
    fn untouched_field_assertion_does_not_confirm_a_partly_changed_literal() {
        let mut probe = builder_override_probe(
            ProbeFamily::ReturnValue,
            "RetryBuilder { attempts: 4, delay_ms: 100 }",
        );
        probe.before = Some("RetryBuilder { attempts: 3, delay_ms: 100 }".to_string());
        let untouched = builder_override_test(
            "let retry = RetryBuilder::new().build();",
            "assert_eq!(retry.delay_ms, 100);",
        );
        let (_, discriminate, _) =
            builder_reveal_evidence(&probe, &[(&untouched, RelationReason::DirectOwnerCall)]);
        assert_ne!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );
        let changed = builder_override_test(
            "let retry = RetryBuilder::new().build();",
            "assert_eq!(retry.attempts, 4);",
        );
        let (_, discriminate, _) =
            builder_reveal_evidence(&probe, &[(&changed, RelationReason::DirectOwnerCall)]);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );
        // Control: with no `before`, every field stays in play.
        probe.before = None;
        let (_, discriminate, _) =
            builder_reveal_evidence(&probe, &[(&untouched, RelationReason::DirectOwnerCall)]);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );
    }

    /// Controls for the builder override: reading the default with no
    /// setter, a setter on another field, a discarded setter result, and a
    /// setter inside an argument all still observe the changed literal.
    #[test]
    fn struct_literal_default_field_read_stays_exposed() {
        for (statement, assertion) in [
            (
                "let retry = RetryBuilder::new().build();",
                "assert_eq!(retry.attempts, 3);",
            ),
            (
                "let retry = RetryBuilder::new().delay_ms(5).build();",
                "assert_eq!(retry.attempts, 3);",
            ),
            (
                "let builder = RetryBuilder::new(); builder.with_attempts(5); let retry = builder.build();",
                "assert_eq!(retry.attempts, 3);",
            ),
            (
                "let retry = RetryBuilder::new().with_other(other.attempts(5)).build();",
                "assert_eq!(retry.attempts, 3);",
            ),
        ] {
            let test = builder_override_test(statement, assertion);
            for probe in [
                builder_override_probe(
                    ProbeFamily::ReturnValue,
                    "RetryBuilder { attempts: 4, delay_ms: 100 }",
                ),
                builder_override_probe(ProbeFamily::FieldConstruction, "attempts: 4"),
            ] {
                let (_observe, discriminate, _related) =
                    builder_reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
                assert_eq!(
                    discriminate.state,
                    StageState::Yes,
                    "{statement} / {}: {}",
                    probe.expression,
                    discriminate.summary
                );
            }
        }
    }

    /// A MatchArm probe whose expression DOES have a token that appears in the
    /// assertion text (token_match) must stay exposed (StageState::Yes).
    #[test]
    fn match_arm_probe_with_token_match_keeps_discriminate_yes() {
        // probe expression "Status::Idle => 0," — Idle and Status are extractable
        let probe = owned_probe(ProbeFamily::MatchArm, "Status::Idle => 0,", "classify");
        let test = test_with_assertions(
            "idle_arm_returns_zero",
            vec![oracle(
                "assert_eq!(classify(Status::Idle), 0);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(observe.state, StageState::Yes);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "token_match on Idle must keep discriminate Yes (no over-correction)"
        );
    }

    /// A ReturnValue probe whose single related test has a family-matching assertion
    /// but NO token referencing the changed expression must downgrade to Weak.
    /// This inverts the former bug-locking test
    /// `non_match_arm_probe_family_match_only_keeps_discriminate_yes`.
    #[test]
    fn return_value_family_match_only_without_token_downgrades_discriminate_to_weak() {
        // "value + 1" — tokens: ["value"] (len 5). Assertion "assert_eq!(compute(), 42);"
        // has no occurrence of "value", so has_token_match=false.
        let probe = probe(ProbeFamily::ReturnValue, "value + 1");
        let test = test_with_assertions(
            "returns_incremented",
            vec![oracle(
                "assert_eq!(compute(), 42);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "ReturnValue probe with no token_match must downgrade to Weak (observation_unverified)"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "summary must name the reason: got `{}`",
            discriminate.summary
        );
    }

    /// A ReturnValue probe whose assertion text CONTAINS a token from the probe
    /// expression must stay exposed (StageState::Yes) — no over-correction.
    #[test]
    fn return_value_with_token_match_keeps_discriminate_yes() {
        // "score + 1" — tokens: ["score"] (len 5). Assertion contains "score".
        let probe = owned_probe(ProbeFamily::ReturnValue, "score + 1", "score");
        let test = test_with_assertions(
            "score_incremented",
            vec![oracle(
                "assert_eq!(score(), 6);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "ReturnValue probe with token_match must stay Yes (no over-correction)"
        );
    }

    /// A FieldConstruction probe whose single assertion has a dot (family_match)
    /// but no token referencing the specific changed field must downgrade to Weak.
    #[test]
    fn field_construction_family_match_only_without_token_downgrades_to_weak() {
        // "priority: 3" — tokens: ["priority"] (len 8). Assertion "assert_eq!(item.id, 3);"
        // does not contain "priority".
        let probe = probe(ProbeFamily::FieldConstruction, "priority: 3");
        let test = test_with_assertions(
            "item_has_id",
            vec![oracle(
                "assert_eq!(item.id, 3);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "FieldConstruction probe with no token_match must downgrade to Weak"
        );
    }

    /// A FieldConstruction probe whose assertion references the exact changed field
    /// must stay exposed (StageState::Yes).
    #[test]
    fn field_construction_with_token_match_keeps_discriminate_yes() {
        // "priority: 3" — tokens: ["priority"]. Assertion "assert_eq!(make_item(), Item { priority: 3 });"
        // contains "priority".
        let probe = owned_probe(ProbeFamily::FieldConstruction, "priority: 3", "make_item");
        let test = test_with_assertions(
            "item_has_priority",
            vec![oracle(
                "assert_eq!(make_item(), Item { priority: 3 });",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "FieldConstruction probe with token_match on priority must stay Yes"
        );
    }

    /// A SideEffect probe whose single PLAIN assertion has neither a token
    /// referencing the changed effect NOR an effect-observer kind (no mock,
    /// snapshot, or whole-object) must emit observation_unverified. This is the
    /// genuinely-blind case: the assertion only fired via the single-assertion
    /// escape hatch.
    #[test]
    fn side_effect_plain_assertion_without_token_or_observer_emits_observation_unverified() {
        // "send_notification(user_id)" — tokens: ["send", "notification", "user"].
        // Assertion "assert!(ran);" contains none of those, and is not a mock,
        // snapshot, or whole-object observer.
        let probe = probe(ProbeFamily::SideEffect, "send_notification(user_id)");
        let test = test_with_assertions(
            "ran",
            vec![oracle(
                "assert!(ran);",
                OracleKind::Unknown,
                OracleStrength::Unknown,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "SideEffect probe with no token and no effect observer must downgrade to Weak"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "plain non-observing assertion must emit observation_unverified: got `{}`",
            discriminate.summary
        );
    }

    /// REGRESSION LOCK (#1216 second-pass): a SideEffect probe whose single
    /// matched assertion is a genuine MOCK EXPECTATION that kind-matches the seam
    /// but shares NO token with the probe expression must NOT emit
    /// observation_unverified. The mock observes the effect; downgrading it to
    /// observation_unverified would be a false weakening. (It may still be Weak
    /// via the Medium-strength path, but never via observation_unverified.)
    #[test]
    fn side_effect_mock_observer_without_token_clears_observation_unverified() {
        // "send_notification(user_id)" — tokens: ["send", "notification", "user"].
        // Assertion "mock.verify();" shares no token but is a MockExpectation,
        // i.e. a genuine effect observer.
        let probe = probe(ProbeFamily::SideEffect, "send_notification(user_id)");
        let test = test_with_assertions(
            "notification_checked",
            vec![oracle(
                "mock.verify();",
                OracleKind::MockExpectation,
                OracleStrength::Medium,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "a genuine mock observer must clear observation_unverified even without a token: got `{}`",
            discriminate.summary
        );
    }

    /// REGRESSION LOCK (#1216 second-pass): a CallDeletion probe whose single
    /// matched assertion is a whole-object equality (a genuine effect observer)
    /// sharing no token must NOT emit observation_unverified. Whole-object
    /// equality captures the resulting persisted state, so it observes the
    /// effect even without naming the changed call token.
    #[test]
    fn call_deletion_whole_object_observer_without_token_clears_observation_unverified() {
        // "persist_audit(record)" — tokens: ["persist", "audit", "record"].
        // Assertion "assert_eq!(store, expected);" shares no token but is a
        // WholeObjectEquality effect observer (Strong).
        let probe = probe(ProbeFamily::CallDeletion, "persist_audit(record)");
        let test = test_with_assertions(
            "store_matches_expected",
            vec![oracle(
                "assert_eq!(store, expected);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "a whole-object effect observer must clear observation_unverified even without a token: got `{}`",
            discriminate.summary
        );
    }

    #[test]
    fn refused_implicit_kind_preserves_independent_token_confirmation() {
        for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
            let probe = probe(family, "persist_audit(record)");
            let reaching = test_with_assertions("calls_owner", vec![]);
            for (text, expected) in [
                (
                    "assert_eq!(persist_audit(record), expected);",
                    StageState::Weak,
                ),
                ("assert_eq!(parsed, expected);", StageState::Weak),
            ] {
                let observer = test_with_assertions(
                    "refused_implicit",
                    vec![oracle(
                        text,
                        OracleKind::WholeObjectEquality,
                        OracleStrength::Strong,
                    )],
                );
                let (_, discriminate, _, _) = reveal_evidence_with_expression(
                    &probe,
                    &probe.expression,
                    &[
                        (&reaching, RelationReason::DirectOwnerCall),
                        (&observer, RelationReason::SameTestFile),
                    ],
                    &[],
                    &|_, _| false,
                    &|_, _| false,
                    &ReturnOracleAdmission {
                        recording_double_observed: &|_, _| false,
                        expected_operand_value: &|_, _| None,
                        call_cannot_store: &|_, _, _, _| None,
                        captured_log_exact_membership_confirms: &|_, _| false,
                        constructor_starts_empty: &|_, _, _| false,
                        owner_may_exit_before_probe: false,
                        owner_returns_value: true,
                        record_field_line: None,
                        owner_argument_names: &[],
                        getter_reads_key: &|_, _, _| None,
                        collection_argument_observed: &|_, _| false,
                        successful_push_call: &|_, _| false,
                        pushed_literal_observed: &|_, _| false,
                        assigned_field_observed: &|_, _| false,
                        out_parameter_read: &|_, _| None,
                        assertion_has_known_implicit_observer: &|_, _| Some(false),
                        owner_return_pin_required: false,
                        returned_closure_pin_required: false,
                        primitive_bool_projected_result_identity: &|_, _| false,
                        owner_return_pin: &|_, _| false,
                        fixture_receiver_pin: &|_, _| false,
                        wrapper_return_pin: &|_, _| false,
                        reached_tail_pin: &|_, _| false,
                        assertion_admitted: &|_, _| true,
                        sibling_exclusion_admitted: &|_, _| true,
                        // The observer sibling may reach the owner (#9167).
                        proximity_may_reach_owner: &|_| true,
                        assertion_pins_other_function: &|_, _| false,
                        closed_constant_call: &|_, _, _| false,
                        owner_parameters: &[],
                        expected_reaches_owner: &|_, _| false,
                        effect_state_carried: &|_, _| true,
                        effect_observer_identity: &|_, _| false,
                        value_observer_identity: &|_, _| false,
                        setter_writes_field: &|_, _, _| false,
                        getter_reads_field: &|_, _, _| false,
                    },
                    None,
                );
                assert_eq!(discriminate.state, expected, "{}", discriminate.summary);
            }
        }
    }

    #[test]
    fn sibling_effect_kind_cannot_confirm_beside_owner_caller() {
        for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
            let probe = probe(family, "persist_audit(record)");
            let reaching = test_with_assertions("calls_owner", vec![]);
            let sibling = test_with_assertions(
                "parser_only",
                vec![oracle(
                    "assert_eq!(parsed, expected);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            for reason in [RelationReason::SameTestFile, RelationReason::SameModule] {
                // The sibling may reach the owner (#9167).
                let (_, discriminate, related) = reveal_evidence_proximity_reach(
                    &probe,
                    &[
                        (&reaching, RelationReason::DirectOwnerCall),
                        (&sibling, reason),
                    ],
                    &|_| true,
                );
                assert_eq!(
                    discriminate.state,
                    StageState::Weak,
                    "{}",
                    discriminate.summary
                );
                assert!(
                    related.iter().any(|r| r.name == "parser_only"
                        && r.oracle_kind == OracleKind::WholeObjectEquality)
                );
            }
            // A dispatch witness belongs only to the test that carries it.
            let observer = test_with_assertions("implicit_observer", sibling.assertions.clone());
            let (_, implicit, _, _) = reveal_evidence_with_expression(
                &probe,
                &probe.expression,
                &[
                    (&reaching, RelationReason::DirectOwnerCall),
                    (&observer, RelationReason::SameTestFile),
                    (&sibling, RelationReason::SameTestFile),
                ],
                &[],
                &|_, _| false,
                &|_, _| false,
                &ReturnOracleAdmission {
                    recording_double_observed: &|_, _| false,
                    expected_operand_value: &|_, _| None,
                    call_cannot_store: &|_, _, _, _| None,
                    captured_log_exact_membership_confirms: &|_, _| false,
                    constructor_starts_empty: &|_, _, _| false,
                    owner_may_exit_before_probe: false,
                    owner_returns_value: true,
                    record_field_line: None,
                    owner_argument_names: &[],
                    getter_reads_key: &|_, _, _| None,
                    collection_argument_observed: &|_, _| false,
                    successful_push_call: &|_, _| false,
                    pushed_literal_observed: &|_, _| false,
                    assigned_field_observed: &|_, _| false,
                    returned_closure_pin_required: false,
                    out_parameter_read: &|_, _| None,
                    owner_return_pin_required: false,
                    primitive_bool_projected_result_identity: &|_, _| false,
                    owner_return_pin: &|_, _| false,
                    fixture_receiver_pin: &|_, _| false,
                    wrapper_return_pin: &|_, _| false,
                    reached_tail_pin: &|_, _| false,
                    assertion_admitted: &|_, _| true,
                    assertion_has_known_implicit_observer: &|test, _| {
                        (test.name == "implicit_observer").then_some(true)
                    },
                    sibling_exclusion_admitted: &|_, _| true,
                    proximity_may_reach_owner: &|_| true,
                    assertion_pins_other_function: &|_, _| false,
                    closed_constant_call: &|_, _, _| false,
                    owner_parameters: &[],
                    expected_reaches_owner: &|_, _| false,
                    effect_state_carried: &|_, _| true,
                    effect_observer_identity: &|_, _| false,
                    value_observer_identity: &|_, _| false,
                    setter_writes_field: &|_, _, _| false,
                    getter_reads_field: &|_, _, _| false,
                },
                None,
            );
            assert_eq!(implicit.state, StageState::Yes);
            // A solitary proximity observer has no sink identity (#12010).
            let (_, alone, _) =
                reveal_evidence(&probe, &[(&sibling, RelationReason::SameTestFile)]);
            assert_eq!(alone.state, StageState::Weak);
            // A direct/helper relation cannot bind an unrelated sibling oracle.
            for reason in [
                RelationReason::DirectOwnerCall,
                RelationReason::HelperOwnerCall,
            ] {
                let (_, direct, _) = reveal_evidence(
                    &probe,
                    &[
                        (&reaching, RelationReason::DirectOwnerCall),
                        (&sibling, reason),
                    ],
                );
                assert_eq!(direct.state, StageState::Weak);
            }
            // Token confirmation alone still cannot bind this sibling to the sink.
            let token = test_with_assertions(
                "effect_named",
                vec![oracle(
                    "assert_eq!(persist_audit(record), expected);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            let (_, confirmed, _) = reveal_evidence_proximity_reach(
                &probe,
                &[
                    (&reaching, RelationReason::DirectOwnerCall),
                    (&token, RelationReason::SameTestFile),
                ],
                &|_| true,
            );
            assert_eq!(confirmed.state, StageState::Weak);
            // Opaque macro reach alone cannot establish sink identity either.
            let mut opaque = sibling.clone();
            opaque.body = "fixture_setup!();".into();
            let (_, allowed, _) = reveal_evidence(
                &probe,
                &[
                    (&reaching, RelationReason::DirectOwnerCall),
                    (&opaque, RelationReason::SameTestFile),
                ],
            );
            assert_eq!(allowed.state, StageState::Weak);
        }
    }

    /// RIPR-SPEC-0094 Part D (#7046 review): when the effect carrier refuses
    /// a whole-object equality, the effect-observer branch withholds the
    /// confirmation; a token match still confirms on its own.
    #[test]
    fn a_refused_effect_carrier_withholds_only_the_whole_object_observer() {
        let probe = probe(ProbeFamily::CallDeletion, "persist_audit(record)");
        let reveal = |kind: OracleKind, text: &str, carried: bool| {
            let test = test_with_assertions(
                "store_matches_expected",
                vec![oracle(text, kind, OracleStrength::Strong)],
            );
            let carried = move |_: &TestSummary, _: &OracleFact| carried;
            reveal_evidence_with_expression(
                &probe,
                &probe.expression,
                &[(&test, RelationReason::DirectOwnerCall)],
                &[],
                &|_, _| false,
                &|_, _| false,
                &ReturnOracleAdmission {
                    recording_double_observed: &|_, _| false,
                    owner_return_pin_required: false,
                    returned_closure_pin_required: false,
                    primitive_bool_projected_result_identity: &|_, _| false,
                    owner_return_pin: &|_, _| false,
                    fixture_receiver_pin: &|_, _| false,
                    wrapper_return_pin: &|_, _| false,
                    reached_tail_pin: &|_, _| false,
                    assertion_admitted: &|_, _| true,
                    assertion_has_known_implicit_observer: &|_, _| None,
                    sibling_exclusion_admitted: &|_, _| true,
                    proximity_may_reach_owner: &|_| false,
                    assertion_pins_other_function: &|_, _| false,
                    closed_constant_call: &|_, _, _| false,
                    owner_parameters: &[],
                    expected_reaches_owner: &|_, _| false,
                    expected_operand_value: &|_, _| None,
                    effect_state_carried: &carried,
                    effect_observer_identity: &|_, _| false,
                    value_observer_identity: &|_, _| false,
                    setter_writes_field: &|_, _, _| true,
                    collection_argument_observed: &|_, _| false,
                    successful_push_call: &|_, _| false,
                    pushed_literal_observed: &|_, _| false,
                    assigned_field_observed: &|_, _| false,
                    out_parameter_read: &|_, _| None,
                    getter_reads_field: &|_, _, _| false,
                    getter_reads_key: &|_, _, _| None,
                    owner_argument_names: &[],
                    owner_returns_value: true,
                    record_field_line: None,
                    owner_may_exit_before_probe: false,
                    constructor_starts_empty: &|_, _, _| false,
                    call_cannot_store: &|_, _, _, _| None,
                    captured_log_exact_membership_confirms: &|_, _| false,
                },
                None,
            )
            .1
            .summary
        };
        let whole = "assert_eq!(store, expected);";
        assert!(
            !reveal(OracleKind::WholeObjectEquality, whole, true)
                .contains("observation_unverified")
        );
        assert!(
            reveal(OracleKind::WholeObjectEquality, whole, false)
                .contains("observation_unverified")
        );
        // A token match confirms without the effect-observer branch.
        assert!(
            !reveal(
                OracleKind::WholeObjectEquality,
                "assert_eq!(persist_audit(record), expected);",
                false,
            )
            .contains("observation_unverified")
        );
    }

    /// A VALUE family (ReturnValue) must NOT treat a mock/whole-object as an
    /// observation confirmation — only a token_match confirms value families.
    /// This guards against the effect-family relaxation leaking into value
    /// families (the point of #1200/#1216: an ExactValue/whole-object oracle
    /// does not kind-match a value seam's specific sub-expression).
    #[test]
    fn return_value_whole_object_without_token_still_emits_observation_unverified() {
        // "base * SCALE" — tokens: ["base", "SCALE"]. Assertion
        // "assert_eq!(result, expected);" is WholeObjectEquality but shares no
        // token; for a VALUE family this must NOT clear observation_unverified.
        let probe = probe(ProbeFamily::ReturnValue, "base * SCALE");
        let test = test_with_assertions(
            "result_matches_expected",
            vec![oracle(
                "assert_eq!(result, expected);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "ReturnValue (value family) with no token must stay observation_unverified"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "value family must not be cleared by an effect-observer kind: got `{}`",
            discriminate.summary
        );
    }

    /// A SideEffect probe whose assertion references a specific token from the
    /// changed expression must not be downgraded by observation_unverified.
    #[test]
    fn side_effect_with_token_match_keeps_discriminate_not_unverified() {
        // "emit_payment_event(tx)" — tokens: ["emit_payment_event", "tx"] but
        // only "emit_payment_event" (len > 3, well, len 17) would match.
        // Assertion "mock.expect_emit_payment_event();" contains "emit_payment_event".
        let probe = probe(ProbeFamily::SideEffect, "emit_payment_event(tx)");
        let test = test_with_assertions(
            "payment_event_emitted",
            vec![oracle(
                "mock.expect_emit_payment_event();",
                OracleKind::MockExpectation,
                OracleStrength::Medium,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        // MockExpectation yields OracleStrength::Medium → StageState::Weak via
        // the existing Medium oracle path, NOT via observation_unverified.
        // The key invariant: observation_unverified must NOT fire when there IS
        // a token_match — so the summary must not contain "observation_unverified".
        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "token-matched SideEffect must not emit observation_unverified: got `{}`",
            discriminate.summary
        );
    }

    /// A CallDeletion probe whose single assertion fires family_match via
    /// `text.contains("assert")` but contains no token from the changed call
    /// expression must downgrade to Weak.
    #[test]
    fn call_deletion_family_match_only_without_token_downgrades_to_weak() {
        // "log_audit_event(record)" — tokens: ["audit", "event", "record"] (all len > 3).
        // Assertion "assert!(result.is_ok());" does not contain any of those.
        let probe = probe(ProbeFamily::CallDeletion, "log_audit_event(record)");
        let test = test_with_assertions(
            "result_ok",
            vec![oracle(
                "assert!(result.is_ok());",
                OracleKind::BroadError,
                OracleStrength::Weak,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "CallDeletion probe with no token_match must downgrade to Weak"
        );
    }

    /// A CallDeletion probe whose assertion text contains the full call token
    /// must not be downgraded by observation_unverified.
    #[test]
    fn call_deletion_with_token_match_does_not_emit_observation_unverified() {
        // "log_audit_event(record)" — tokens: ["log_audit_event", "record"].
        // Assertion "assert!(log_audit_event());" contains
        // "log_audit_event" as a whole-word match (#2397: the word-boundary
        // check correctly distinguishes `log_audit_event` from a different
        // identifier like `log_audit_event_was_called`).
        let probe = probe(ProbeFamily::CallDeletion, "log_audit_event(record)");
        let test = test_with_assertions(
            "audit_event_logged",
            vec![oracle(
                "assert!(log_audit_event());",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "token-matched CallDeletion must not emit observation_unverified: got `{}`",
            discriminate.summary
        );
    }

    /// MatchArm: type-blind token match — `Mode::Warm` assertion must NOT clear
    /// observation_unverified for a `Mode::Frozen` probe (Part B regression lock).
    #[test]
    fn match_arm_sibling_qualifier_does_not_clear_observation_unverified() {
        // probe expression "Mode::Frozen => -1," — tokens: ["Mode", "Frozen"].
        // Assertion "assert_eq!(classify(Mode::Warm), 1);" contains "Mode" (len 4)
        // but NOT "Frozen" (the variant token). With variant-scoped token_match,
        // "Mode" alone must not clear observation_unverified.
        let probe = probe(ProbeFamily::MatchArm, "Mode::Frozen => -1,");
        let test = test_with_assertions(
            "warm_arm_returns_one",
            vec![oracle(
                "assert_eq!(classify(Mode::Warm), 1);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "Mode::Warm assertion must not confirm Mode::Frozen arm (sibling-qualifier hole)"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "summary must name the reason: got `{}`",
            discriminate.summary
        );
    }

    /// #11552: a same-file test that makes an unindexed call (`.unwrap()`)
    /// may run the owner by name, so it kept the arm confirmation #6297
    /// withholds. Its assertion pinning a different indexed function's result
    /// (`tb.reduce(..)`) is that function's variant, not the owner's.
    #[test]
    fn match_arm_proximity_test_pinning_another_function_cannot_confirm() {
        let probe = probe(
            ProbeFamily::MatchArm,
            "Reduction::Over(extra) => extra < 10,",
        );
        let reaching = test_with_assertions(
            "consume_small",
            vec![oracle(
                "assert!(consume(5));",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let sibling = test_with_assertions(
            "reduce_over",
            vec![oracle(
                "assert_eq!(reduce(107), Reduction::Over(7));",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let related = [
            (&reaching, RelationReason::DirectOwnerCall),
            (&sibling, RelationReason::SameTestFile),
        ];
        let (_, may_reach, _) = reveal_evidence_proximity_reach_pinning(
            &probe,
            &related,
            &|_| true,
            &|_, assertion| assertion.text.contains("reduce("),
        );
        assert_eq!(may_reach.state, StageState::Weak, "{}", may_reach.summary);
        assert_eq!(may_reach.summary, PROXIMITY_CONFIRMATION_WITHHELD);

        // Without the pin, possible reach still does not establish sink identity.
        let (_, unpinned, _) =
            reveal_evidence_proximity_reach_pinning(&probe, &related, &|_| true, &|_, _| false);
        assert_eq!(unpinned.state, StageState::Weak, "{}", unpinned.summary);
    }

    /// #6297: a same-file test that names the arm's variant through another
    /// function cannot confirm the arm while a test that calls the owner is
    /// related, so editing that same-file test cannot move the verdict.
    #[test]
    fn match_arm_proximity_test_cannot_confirm_beside_reaching_test() {
        let probe = probe(ProbeFamily::MatchArm, "Unit::Fortnight => 1_209_600,");
        let reaching = test_with_assertions(
            "seconds_total",
            vec![oracle(
                "assert_eq!(total, 1_814_400);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let token_matches = |assertion: &str| {
            test_with_assertions(
                "from_str_fortnight",
                vec![oracle(
                    assertion,
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )],
            )
        };
        let naming = token_matches(
            r#"assert!(matches!(Unit::from_str("fortnight"), Ok(Unit::Fortnight)));"#,
        );
        let not_naming = token_matches(
            r#"assert_eq!(Unit::from_str("fortnight").map(|u| u == Unit::Week), Ok(false));"#,
        );

        let (_, with_token, _) = reveal_evidence(
            &probe,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&naming, RelationReason::SameTestFile),
            ],
        );
        let (_, without_token, _) = reveal_evidence(
            &probe,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&not_naming, RelationReason::SameTestFile),
            ],
        );

        assert_eq!(with_token.state, StageState::Weak, "{}", with_token.summary);
        assert_eq!(with_token.state, without_token.state);
        assert_eq!(with_token.summary, without_token.summary);
        // The summary must not claim that no assertion names the arm while the
        // same-file test names `Unit::Fortnight`; it says why that test cannot
        // confirm. Without a proximity test the generic summary stays.
        assert_eq!(with_token.summary, PROXIMITY_CONFIRMATION_WITHHELD);
        let (_, reaching_only, _) =
            reveal_evidence(&probe, &[(&reaching, RelationReason::DirectOwnerCall)]);
        assert_eq!(reaching_only.state, StageState::Weak);
        assert_ne!(reaching_only.summary, PROXIMITY_CONFIRMATION_WITHHELD);

        // Alone, the same-file test still lacks sink identity (#12010).
        let (_, alone, _) = reveal_evidence(&probe, &[(&naming, RelationReason::SameTestFile)]);
        assert_eq!(alone.state, StageState::Weak, "{}", alone.summary);

        // A seam callee call runs the callee, not the owner, so it does not
        // withhold the same-file confirmation either.
        let (_, beside_seam, _) = reveal_evidence(
            &probe,
            &[
                (&reaching, RelationReason::SeamCalleeCall),
                (&naming, RelationReason::SameTestFile),
            ],
        );
        assert_eq!(
            beside_seam.state,
            StageState::Weak,
            "{}",
            beside_seam.summary
        );

        // A same-file test that may run the owner (it calls a public wrapper
        // of `seconds`) still lacks an admitted sink-identity witness.
        let (_, may_reach, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&naming, RelationReason::SameTestFile),
            ],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|test| test.name == "from_str_fortnight",
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_eq!(may_reach.state, StageState::Weak, "{}", may_reach.summary);
    }

    /// #7063: an exact error variant is shared by every function returning
    /// that enum, so a same-file pin of another function's
    /// `Err(PayError::Limit)` cannot confirm this owner's
    /// `return Err(PayError::Limit)` while a test that calls the owner is
    /// related. Alone, the same-file test still confirms, as for #6297.
    #[test]
    fn error_variant_proximity_test_cannot_confirm_beside_reaching_test() {
        let reaching = test_with_assertions(
            "a_small_deposit_is_accepted",
            vec![oracle(
                "assert_eq!(deposit_cap(100), Ok(100));",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let other_owner = test_with_assertions(
            "a_large_refund_hits_the_limit",
            vec![oracle(
                "assert!(matches!(refund(20_000), Err(PayError::Limit)));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        for (family, expression) in [
            (ProbeFamily::ErrorPath, "return Err(PayError::Limit);"),
            (
                ProbeFamily::ErrorPath,
                "return Err::<i64, PayError>(PayError::Limit);",
            ),
            (
                ProbeFamily::ReturnValue,
                "return Err::<i64, PayError>(PayError::Limit);",
            ),
            (
                ProbeFamily::ErrorPath,
                "let v = amount.checked_mul(2).ok_or(PayError::Limit)?;",
            ),
        ] {
            let probe = probe(family, expression);
            let (_, beside, _) = reveal_evidence(
                &probe,
                &[
                    (&reaching, RelationReason::DirectOwnerCall),
                    (&other_owner, RelationReason::SameTestFile),
                ],
            );
            assert_ne!(
                beside.state,
                StageState::Yes,
                "{expression}: {}",
                beside.summary
            );
            assert_eq!(
                beside.summary, PROXIMITY_VARIANT_CONFIRMATION_WITHHELD,
                "{expression}"
            );
            let (_, alone, _) =
                reveal_evidence(&probe, &[(&other_owner, RelationReason::SameTestFile)]);
            assert_eq!(
                alone.state,
                StageState::Weak,
                "{expression}: {}",
                alone.summary
            );

            // Possible reach alone does not bind the changed sink (#12010).
            let (_, may_reach, _, _) = reveal_evidence_with_expression(
                &probe,
                &probe.expression,
                &[
                    (&reaching, RelationReason::DirectOwnerCall),
                    (&other_owner, RelationReason::SameTestFile),
                ],
                &[],
                &|_, _| false,
                &|_, _| false,
                &ReturnOracleAdmission {
                    recording_double_observed: &|_, _| false,
                    owner_return_pin_required: false,
                    returned_closure_pin_required: false,
                    primitive_bool_projected_result_identity: &|_, _| false,
                    owner_return_pin: &|_, _| false,
                    fixture_receiver_pin: &|_, _| false,
                    wrapper_return_pin: &|_, _| false,
                    reached_tail_pin: &|_, _| false,
                    assertion_admitted: &|_, _| true,
                    assertion_has_known_implicit_observer: &|_, _| None,
                    sibling_exclusion_admitted: &|_, _| true,
                    proximity_may_reach_owner: &|test| test.name == "a_large_refund_hits_the_limit",
                    assertion_pins_other_function: &|_, _| false,
                    closed_constant_call: &|_, _, _| false,
                    owner_parameters: &[],
                    expected_reaches_owner: &|_, _| false,
                    expected_operand_value: &|_, _| None,
                    effect_state_carried: &|_, _| true,
                    effect_observer_identity: &|_, _| false,
                    value_observer_identity: &|_, _| false,
                    setter_writes_field: &|_, _, _| true,
                    collection_argument_observed: &|_, _| false,
                    successful_push_call: &|_, _| false,
                    pushed_literal_observed: &|_, _| false,
                    assigned_field_observed: &|_, _| false,
                    out_parameter_read: &|_, _| None,
                    getter_reads_field: &|_, _, _| false,
                    getter_reads_key: &|_, _, _| None,
                    owner_argument_names: &[],
                    owner_returns_value: true,
                    record_field_line: None,
                    owner_may_exit_before_probe: false,
                    constructor_starts_empty: &|_, _, _| false,
                    call_cannot_store: &|_, _, _, _| None,
                    captured_log_exact_membership_confirms: &|_, _| false,
                },
                None,
            );
            assert_eq!(
                may_reach.state,
                StageState::Weak,
                "{expression}: {}",
                may_reach.summary
            );
        }

        // A change confined to the payload line of a multiline turbofish
        // leaves only `PayError::Limit,` in the probe expression; the guard
        // reads the enclosing constructor from the analysis expression.
        let payload_probe = probe(ProbeFamily::ErrorPath, "PayError::Limit,");
        let (_, payload_beside, _, _) = reveal_evidence_with_expression(
            &payload_probe,
            "return Err::<i64, PayError>(\n    PayError::Limit,\n);",
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&other_owner, RelationReason::SameTestFile),
            ],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        assert_ne!(
            payload_beside.state,
            StageState::Yes,
            "{}",
            payload_beside.summary
        );
        assert_eq!(
            payload_beside.summary,
            PROXIMITY_VARIANT_CONFIRMATION_WITHHELD
        );

        // A custom `MyErr::<E>(E::X)` constructor names no `Result::Err`
        // variant, so the guard does not apply to it.
        let custom_probe = probe(
            ProbeFamily::ReturnValue,
            "return MyErr::<PayError>(PayError::Limit);",
        );
        let (_, custom_beside, _) = reveal_evidence(
            &custom_probe,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&other_owner, RelationReason::SameTestFile),
            ],
        );
        assert_ne!(
            custom_beside.summary,
            PROXIMITY_VARIANT_CONFIRMATION_WITHHELD
        );

        // A return value that names no error variant still needs sink identity;
        // possible reach through a same-file sibling cannot supply it (#12010).
        let ok_probe = probe(ProbeFamily::ReturnValue, "return Ok(amount + 1);");
        let same_file_ok = test_with_assertions(
            "refund_adds_one",
            vec![oracle(
                "assert_eq!(refund(1), Ok(amount + 1));",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_, ok_beside, _) = reveal_evidence_proximity_reach(
            &ok_probe,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&same_file_ok, RelationReason::SameTestFile),
            ],
            &|_| true,
        );
        assert_ne!(ok_beside.summary, PROXIMITY_VARIANT_CONFIRMATION_WITHHELD);
        assert_eq!(ok_beside.state, StageState::Weak, "{}", ok_beside.summary);
    }

    /// #9167: beside a test that calls the owner, a same-file test that cannot
    /// reach the owner supplies no observation or oracle for any value
    /// family; one that may reach it, or an opaque-macro body, keeps crediting.
    #[test]
    fn unrelated_proximity_test_supplies_no_oracle_beside_a_reaching_test() {
        let reaching = test_with_assertions("make_smoke", Vec::new());
        let unrelated = test_with_assertions(
            "other_test",
            vec![oracle(
                "assert_eq!(other(1), 2);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        for family in [
            ProbeFamily::ReturnValue,
            ProbeFamily::FieldConstruction,
            ProbeFamily::Predicate,
        ] {
            let probe = probe(family, "input + 2");
            let related = [
                (&reaching, RelationReason::DirectOwnerCall),
                (&unrelated, RelationReason::SameTestFile),
            ];
            let (observe, discriminate, rows) =
                reveal_evidence_proximity_reach(&probe, &related, &|_| false);
            assert_eq!(observe.state, StageState::No, "{}", observe.summary);
            assert_ne!(discriminate.state, StageState::Yes);
            assert!(
                rows.iter()
                    .any(|row| row.name == "other_test"
                        && row.miss == Some(RelatedTestMiss::NoCallPath)),
                "the unrelated assertion stays visible and uncredited: {rows:?}"
            );
            let (observe, _, _) = reveal_evidence_proximity_reach(&probe, &related, &|_| true);
            assert_eq!(observe.state, StageState::Yes, "{}", observe.summary);
            // Without a reaching test the proximity oracle keeps its reading.
            let (observe, _, _) = reveal_evidence_proximity_reach(
                &probe,
                &[(&unrelated, RelationReason::SameTestFile)],
                &|_| false,
            );
            assert_eq!(observe.state, StageState::Yes, "{}", observe.summary);
        }
        let ret_probe = probe(ProbeFamily::ReturnValue, "input + 2");
        let strong = || {
            vec![oracle(
                "assert_eq!(other(1), 2);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )]
        };
        // An opaque macro in the proximity test's body may expand to an owner
        // call, so it keeps crediting.
        let opaque = test_with_body_assertions("opaque", "run_cases!(other, 1);", strong());
        let (observe, _, _) = reveal_evidence_proximity_reach(
            &ret_probe,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&opaque, RelationReason::SameTestFile),
            ],
            &|_| false,
        );
        assert_eq!(observe.state, StageState::Yes, "{}", observe.summary);
        // An owner-reaching test whose assertion sits in an unreadable macro
        // may carry the oracle itself, so a sibling's oracle stays credited.
        let macro_reaching =
            test_with_body_assertions("macro_reaching", "assert_rate!(owner(4), 12);", Vec::new());
        let unrelated_sibling = test_with_assertions("unrelated_sibling", strong());
        let (observe, _, _) = reveal_evidence_proximity_reach(
            &ret_probe,
            &[
                (&macro_reaching, RelationReason::DirectOwnerCall),
                (&unrelated_sibling, RelationReason::SameTestFile),
            ],
            &|_| false,
        );
        assert_eq!(observe.state, StageState::Yes, "{}", observe.summary);
        // The same rule covers a same-module relation.
        let module_test = test_with_assertions("module_test", strong());
        let related = [
            (&reaching, RelationReason::DirectOwnerCall),
            (&module_test, RelationReason::SameModule),
        ];
        let (observe, _, _) = reveal_evidence_proximity_reach(&ret_probe, &related, &|_| false);
        assert_eq!(observe.state, StageState::No, "{}", observe.summary);
        // Shared-variant probes keep their own confirmation-withheld path:
        // the proximity strength is still credited (not `no_call_path`).
        let arm = probe(ProbeFamily::MatchArm, "Mode::Frozen => -1,");
        let (_, _, rows) = reveal_evidence_proximity_reach(
            &arm,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&unrelated, RelationReason::SameTestFile),
            ],
            &|_| false,
        );
        assert!(
            rows.iter()
                .all(|row| row.miss != Some(RelatedTestMiss::NoCallPath)),
            "{rows:?}"
        );
    }

    /// MatchArm: assertion containing the specific VARIANT token confirms the arm.
    #[test]
    fn match_arm_variant_token_match_keeps_discriminate_yes() {
        // probe expression "Mode::Frozen => -1," — variant "Frozen" appears in assertion.
        let probe = owned_probe(ProbeFamily::MatchArm, "Mode::Frozen => -1,", "classify");
        let test = test_with_assertions(
            "frozen_arm_returns_minus_one",
            vec![oracle(
                "assert_eq!(classify(Mode::Frozen), -1);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "Frozen variant in assertion must confirm observation (no over-correction)"
        );
    }

    // --- Predicate must NOT be affected; ErrorPath now requires token/variant confirmation ---

    /// Predicate probes do not require token confirmation and must not be
    /// affected by the observation_unverified logic. The exemption covers
    /// assertions that read a runtime value (`value` here); a constant of
    /// another pure function is dropped before matching (#15476, next test).
    #[test]
    fn predicate_probe_family_match_only_keeps_discriminate_yes() {
        let probe = probe(ProbeFamily::Predicate, "x > 0");
        let test = test_with_assertions(
            "check_positive",
            vec![oracle(
                "assert!(value >= 3);",
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        // RelationalCheck → OracleStrength::Weak → StageState::Weak, but NOT
        // via observation_unverified.
        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "Predicate probe must not emit observation_unverified: got `{}`",
            discriminate.summary
        );
    }

    /// #15476: the token-confirmation exemption above does not let a
    /// constant credit a predicate. An unconditional assertion that compares
    /// only a closed pure function's call on literal arguments
    /// (`assert_eq!(label(0), "zero")`) is dropped like `assert!(true)`, so a
    /// test that merely calls the owner observes nothing. The same assertion
    /// keeps its credit when the callee is not vouched closed.
    #[test]
    fn predicate_probe_credits_no_constant_of_another_pure_function() {
        let probe = probe(ProbeFamily::Predicate, "total > 200");
        let test = test_with_body_assertions(
            "smoke",
            "fn smoke() {\n    let _ = discount(50);\n    assert_eq!(label(0), \"zero\");\n}",
            vec![OracleFact {
                line: 3,
                ..oracle(
                    "assert_eq!(label(0), \"zero\");",
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )
            }],
        );
        let related = [(&test, RelationReason::DirectOwnerCall)];
        let (observe, discriminate, rows) =
            reveal_evidence_closed_constant(&probe, &related, &|_, _, path| path == "label");
        assert_eq!(observe.state, StageState::No, "{}", observe.summary);
        assert_eq!(
            discriminate.state,
            StageState::No,
            "{}",
            discriminate.summary
        );
        assert_eq!(
            rows.first().and_then(|row| row.miss),
            Some(RelatedTestMiss::AssertionNotObserving)
        );
        let (observe, discriminate, _) =
            reveal_evidence_closed_constant(&probe, &related, &|_, _, _| false);
        assert_eq!(observe.state, StageState::Yes);
        // #12010: the assertion still observes through token confirmation,
        // but it names no sink-level identity for the changed predicate (it
        // asserts on another function's constant), so discrimination stays
        // weak. The closed-constant drop above is what removes observation
        // entirely; identity is a separate gate.
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{}",
            discriminate.summary
        );
        assert!(discriminate.summary.contains("identity_unresolved"));
    }

    /// #15476: only a test tied to the owner by a reach relation drops a
    /// closed constant. The same test related only by file or module
    /// proximity, or only by name, keeps its earlier reading even when the
    /// callee is vouched closed.
    #[test]
    fn closed_constant_drop_needs_a_reach_relation() {
        let probe = probe(ProbeFamily::Predicate, "total > 200");
        let test = test_with_body_assertions(
            "smoke",
            "fn smoke() {\n    let _ = discount(50);\n    assert_eq!(label(0), \"zero\");\n}",
            vec![OracleFact {
                line: 3,
                ..oracle(
                    "assert_eq!(label(0), \"zero\");",
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )
            }],
        );
        for reason in [RelationReason::SameTestFile, RelationReason::SameModule] {
            let (observe, _, _) =
                reveal_evidence_closed_constant(&probe, &[(&test, reason)], &|_, _, path| {
                    path == "label"
                });
            assert_eq!(observe.state, StageState::Yes, "{reason:?}");
        }
    }

    // --- RIPR-SPEC-0107: ErrorPath now requires variant/token confirmation ---

    /// RIPR-SPEC-0107 Control A (REPRO): an ErrorPath probe with ONLY a broad
    /// `is_err()` oracle and a sibling `ExactValue` result (no variant-pinning
    /// oracle) must downgrade to `weakly_exposed` via `observation_unverified`.
    /// This is the fake-clean being fixed: the sibling oracle cannot confirm the
    /// changed error variant is specifically observed.
    #[test]
    fn error_path_broad_oracle_only_downgrades_discriminate_to_weak() {
        let probe = probe(ProbeFamily::ErrorPath, "Err(AuthError::RevokedToken)");
        let test = test_with_assertions(
            "revoked_token_fails",
            vec![oracle(
                "assert!(result.is_err());",
                OracleKind::BroadError,
                OracleStrength::Weak,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "ErrorPath probe with only a broad is_err() oracle must downgrade to Weak (observation_unverified)"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "broad is_err() must emit observation_unverified for ErrorPath: got `{}`",
            discriminate.summary
        );
    }

    /// RIPR-SPEC-0107 Control A continued: an ErrorPath probe with a sibling
    /// `ExactValue` oracle (no variant token in assertion) must also downgrade.
    /// An `assert_eq!(validate_or_default(""), "guest")` oracle credits the
    /// happy-path return value, not the error variant — it must NOT promote
    /// the error_path seam to `exposed`.
    #[test]
    fn error_path_sibling_exact_value_oracle_downgrades_discriminate_to_weak() {
        let probe = probe(ProbeFamily::ErrorPath, "Err(ParseError::TooLong(len))");
        let test = test_with_assertions(
            "default_value_returned",
            vec![oracle(
                "assert_eq!(validate_or_default(\"\"), \"guest\");",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "ErrorPath probe with a sibling ExactValue oracle (no variant token) must downgrade to Weak"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "sibling ExactValue oracle must emit observation_unverified for ErrorPath: got `{}`",
            discriminate.summary
        );
    }

    /// RIPR-SPEC-0107 Control B (MUST-NOT-OVER-CORRECT): an ErrorPath probe
    /// backed by a real variant-pinning oracle (`assert_eq!(err, ParseError::TooLong(12))`)
    /// must STAY `exposed`. The RIPR-SPEC-0106/#1252 variant-credit path sets
    /// `has_token_match=true` for a genuine `ExactErrorVariant` oracle whose
    /// text contains the probe's specific variant token, clearing
    /// `observation_unverified`.
    #[test]
    fn error_path_exact_variant_oracle_keeps_discriminate_yes() {
        // Probe: Err(ParseError::TooLong(len)) — variant token "TooLong".
        // Assertion: assert_eq!(err, ParseError::TooLong(12)) — contains "TooLong".
        // #7063: the change replaced the variant (`Empty` -> `TooLong`), so a
        // variant pin sees it; a payload-only change needs the whole-value pin
        // (`a_payload_change_needs_the_whole_value_owner_pin`).
        let probe = Probe {
            before: Some("Err(ParseError::Empty)".to_string()),
            ..owned_probe(
                ProbeFamily::ErrorPath,
                "Err(ParseError::TooLong(len))",
                "parse",
            )
        };
        let test = test_with_assertions(
            "too_long_error_pinned",
            vec![oracle(
                "assert_eq!(parse(), Err(ParseError::TooLong(12)));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "ErrorPath probe with a genuine variant-pinning ExactErrorVariant oracle must stay exposed (no over-correction)"
        );
        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "variant-confirmed oracle must NOT emit observation_unverified: got `{}`",
            discriminate.summary
        );
        // Repo mode has no old text: the change may sit only in the payload,
        // so the same equality confirms through the owner-return pin alone.
        let unknown_before = Probe {
            before: None,
            ..probe.clone()
        };
        assert_eq!(
            discriminate_with_owner_pin(&unknown_before, &unknown_before.expression, &test, true)
                .state,
            StageState::Yes
        );
        assert_ne!(
            discriminate_with_owner_pin(&unknown_before, &unknown_before.expression, &test, false)
                .state,
            StageState::Yes
        );
    }

    /// PR #6786 review blocker: an `exact_value` `assert!(matches!(e,
    /// Sibling))` (the line-level fact inside a match arm) shares only the
    /// enum qualifier with a changed `Err(PayError::Insufficient)`. It must
    /// not confirm the changed error path for any variant-carrying family;
    /// the exact-variant spelling of the same assertion still does.
    #[test]
    fn sibling_variant_exact_value_pin_cannot_confirm_a_changed_error_variant() {
        let sibling = test_with_assertions(
            "limit_is_pinned",
            vec![oracle(
                "assert!(matches!(pay(), Err(PayError::Limit)))",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let exact = test_with_assertions(
            "insufficient_is_pinned",
            vec![oracle(
                "assert!(matches!(pay(), Err(PayError::Insufficient)))",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        for family in [
            ProbeFamily::ErrorPath,
            ProbeFamily::ReturnValue,
            ProbeFamily::FieldConstruction,
        ] {
            let probe = owned_probe(family.clone(), "return Err(PayError::Insufficient);", "pay");
            let (_observe, discriminate, _related) =
                reveal_evidence(&probe, &[(&sibling, RelationReason::DirectOwnerCall)]);
            assert_ne!(
                discriminate.state,
                StageState::Yes,
                "{family:?}: a PayError::Limit pin must not discriminate PayError::Insufficient: {}",
                discriminate.summary
            );
            let (_observe, discriminate, _related) =
                reveal_evidence(&probe, &[(&exact, RelationReason::DirectOwnerCall)]);
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "{family:?}: the exact-variant pin stays the positive control: {}",
                discriminate.summary
            );
        }
    }

    /// #6695 fallback (`error_path_variant_path` → `question_mark_error_variant`
    /// through `changed_error_variant`): an `ok_or_else(|| Variant)?` line has
    /// no `Err(` construction, so without the fallback it carried no variant
    /// identity and a sibling `ExactErrorVariant` pin confirmed it through
    /// the shared `CodeError` qualifier.
    #[test]
    fn ok_or_question_mark_line_carries_its_variant_into_the_sibling_gate() {
        const LINE: &str = "let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;";
        assert_eq!(
            error_path_variant_path(LINE).as_deref(),
            Some("CodeError::NotDigit")
        );
        assert_eq!(
            error_path_variant_path("let d = digit(c).ok_or(CodeError::NotDigit)?;").as_deref(),
            Some("CodeError::NotDigit")
        );
        assert_eq!(
            error_path_variant_path("let d = digit(c).ok_or(CodeError::NotDigit);"),
            None
        );
        let probe = owned_probe(ProbeFamily::ErrorPath, LINE, "parse_code");
        let sibling = test_with_assertions(
            "too_long_is_pinned",
            vec![oracle(
                "assert_eq!(parse_code(), Err(CodeError::TooLong));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&sibling, RelationReason::DirectOwnerCall)]);
        assert_ne!(
            discriminate.state,
            StageState::Yes,
            "a CodeError::TooLong pin must not discriminate the ok_or NotDigit line: {}",
            discriminate.summary
        );
        let exact = test_with_assertions(
            "not_digit_is_pinned",
            vec![oracle(
                "assert_eq!(parse_code(), Err(CodeError::NotDigit));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&exact, RelationReason::DirectOwnerCall)]);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "the exact NotDigit pin stays the positive control: {}",
            discriminate.summary
        );
    }

    #[test]
    fn names_only_sibling_variants_requires_a_sibling_path_and_no_changed_path() {
        let check = |text| names_only_sibling_variants(text, "PayError", "Insufficient");
        assert!(check("assert!(matches!(e, PayError::Limit))"));
        assert!(check("assert_eq!(e, crate::PayError :: Limit)"));
        // The changed variant named through the qualifier is never a sibling pin.
        assert!(!check("assert!(matches!(e, PayError::Insufficient))"));
        assert!(!check(
            "assert!(matches!(e, PayError::Limit | PayError::Insufficient))"
        ));
        // No qualified path: not decided by this gate.
        assert!(!check("assert_eq!(withdraw(1, 2).is_err(), true)"));
        assert!(!check("assert!(matches!(e, Limit))"));
        // A longer identifier sharing the qualifier's suffix is not the enum.
        assert!(!check("assert!(matches!(e, OtherPayError::Limit))"));
        // Message text is masked.
        assert!(!check("assert!(e.is_err(), \"PayError::Limit expected\")"));
    }

    #[test]
    fn error_path_parser_context_cannot_replace_emitted_probe_variant() {
        // #7063: the change replaced the variant (`Empty` -> `TooLong`), so a
        // variant pin sees it; a payload-only change needs the whole-value pin
        // (`a_payload_change_needs_the_whole_value_owner_pin`).
        let probe = Probe {
            before: Some("Err(ParseError::Empty)".to_string()),
            ..owned_probe(
                ProbeFamily::ErrorPath,
                "Err(ParseError::TooLong(len))",
                "parse",
            )
        };
        let test = test_with_assertions(
            "too_long_is_exact",
            vec![oracle(
                "assert_eq!(parse(), Err(ParseError::TooLong(12)));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );

        let (_observe, discriminate, _related, _) = reveal_evidence_with_expression(
            &probe,
            "Err(ParseError::SiblingVariant)",
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters: &[],
                expected_reaches_owner: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "the emitted exact variant remains authoritative when parser context resolves a sibling"
        );
        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "variant fallback must preserve exact-error confirmation: got `{}`",
            discriminate.summary
        );
        // With no old text the emitted variant confirms only through the
        // owner-return pin.
        let unknown_before = Probe {
            before: None,
            ..probe.clone()
        };
        assert_eq!(
            discriminate_with_owner_pin(
                &unknown_before,
                "Err(ParseError::SiblingVariant)",
                &test,
                true
            )
            .state,
            StageState::Yes
        );
        assert_ne!(
            discriminate_with_owner_pin(
                &unknown_before,
                "Err(ParseError::SiblingVariant)",
                &test,
                false
            )
            .state,
            StageState::Yes
        );
    }

    /// RIPR-SPEC-0107 Control B continued: `matches!(err, ParseError::TooLong(_))`
    /// also pins the variant token and must keep the seam `exposed`.
    #[test]
    fn error_path_matches_variant_oracle_keeps_discriminate_yes() {
        // #7063: the change replaced the variant (`Empty` -> `TooLong`), so a
        // variant pin sees it; a payload-only change needs the whole-value pin
        // (`a_payload_change_needs_the_whole_value_owner_pin`).
        let probe = Probe {
            before: Some("Err(ParseError::Empty)".to_string()),
            ..owned_probe(
                ProbeFamily::ErrorPath,
                "Err(ParseError::TooLong(len))",
                "parse",
            )
        };
        let test = test_with_assertions(
            "too_long_error_matches",
            vec![oracle(
                "assert!(matches!(parse(), Err(ParseError::TooLong(_))));",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "ErrorPath probe with a matches! variant oracle must stay exposed"
        );
        // #7063: the same `matches!` cannot see a change confined to the
        // payload (`TooLong(len - 1)` -> `TooLong(len)`).
        let payload_only = Probe {
            before: Some("Err(ParseError::TooLong(len - 1))".to_string()),
            ..probe.clone()
        };
        let (_observe, payload_discriminate, _related) =
            reveal_evidence(&payload_only, &[(&test, RelationReason::DirectOwnerCall)]);
        assert_ne!(
            payload_discriminate.state,
            StageState::Yes,
            "a variant-only matches! must not confirm a payload-only change"
        );
    }

    /// RIPR-SPEC-0107 Control C (CROSS-SURFACE / IS-EFFECT-FAMILY guard):
    /// `is_effect_family` must return false for `ErrorPath`, ensuring that a
    /// mock/snapshot cannot clear `observation_unverified` for an error seam.
    /// Only a genuine variant-pinning oracle may confirm it.
    #[test]
    fn error_path_is_not_effect_family() {
        assert!(
            !is_effect_family(&ProbeFamily::ErrorPath),
            "ErrorPath must not be classified as an effect family (mocks must not clear observation_unverified)"
        );
    }

    // ── Short-token word-boundary matching (#2397) ───────────────────────────

    #[test]
    fn whole_word_match_accepts_short_token_in_field_access() {
        assert!(contains_as_whole_word("assert_eq!(result.id, 42)", "id"));
    }

    #[test]
    fn whole_word_match_accepts_short_token_in_equality() {
        assert!(contains_as_whole_word("assert!(id == 42)", "id"));
    }

    #[test]
    fn whole_word_match_rejects_short_token_as_substring() {
        // The anti-substring property: `id` must NOT match inside `provider`
        // or `middle`. This is what the old `> 3` gate tried to protect
        // against — word-boundary matching achieves it without filtering by
        // length.
        assert!(!contains_as_whole_word("provider", "id"));
        assert!(!contains_as_whole_word("middle", "id"));
        assert!(!contains_as_whole_word("candidate", "id"));
    }

    #[test]
    fn whole_word_match_accepts_long_token() {
        // Long tokens that matched under the old gate still match.
        assert!(contains_as_whole_word(
            "assert_eq!(priority, high)",
            "priority"
        ));
    }

    #[test]
    fn whole_word_match_rejects_empty_token() {
        assert!(!contains_as_whole_word("anything", ""));
    }

    #[test]
    fn whole_word_match_steps_past_non_ascii_token_without_panicking() {
        // A rejected first occurrence of a token that starts with a
        // multibyte char (`new_заказ`) must advance by that char's width,
        // not one byte, or the next `find` slices inside the char.
        assert!(!contains_as_whole_word(
            "assert_eq!(total(new_заказ), 3);",
            "заказ"
        ));
        assert!(contains_as_whole_word("new_заказ + заказ", "заказ"));
    }

    #[test]
    fn mutating_collection_a_while_asserting_b_stays_unverified() {
        let probe = probe(ProbeFamily::SideEffect, "items.push(5)");
        for (name, assertions) in [
            (
                "wrong_collection",
                vec![oracle(
                    "assert_eq!(other, expected);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            ),
            (
                "expected_side_token",
                vec![oracle(
                    "assert_eq!(other, items);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            ),
            (
                "return_only",
                vec![oracle(
                    "assert_eq!(result, 5);",
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )],
            ),
            (
                "callee_name_string",
                vec![oracle(
                    "assert!(label.contains(\"record_items\"));",
                    OracleKind::RelationalCheck,
                    OracleStrength::Weak,
                )],
            ),
            (
                "unrelated_mock",
                vec![oracle(
                    "mock.verify();",
                    OracleKind::MockExpectation,
                    OracleStrength::Medium,
                )],
            ),
        ] {
            let test = test_with_assertions(name, assertions);
            let (_observe, discriminate, _related) =
                reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
            assert_eq!(
                discriminate.state,
                StageState::Weak,
                "{name} must stay weakly discriminating"
            );
            assert!(
                discriminate.summary.contains("observation_unverified"),
                "{name} must not confirm a different observer: got `{}`",
                discriminate.summary
            );
        }
    }

    /// #8051 / #8141 review: in every recognized form, an assertion
    /// expecting the written collection empty caps both effect families at
    /// weak and leaves the observation unconfirmed when the owner may
    /// leave before the changed push. Without an earlier exit the push
    /// ran, so the canonical form keeps its strength, and a non-empty
    /// expectation is never capped. The owner-wide flag is the accepted
    /// boundary: the cap cannot read which path one test took, so a test
    /// that bypasses the exit and empties the collection again is capped
    /// with it (recorded in RIPR-SPEC-0228).
    #[test]
    fn empty_collection_expectations_cap_effect_families_only_after_an_early_exit() {
        let forms = [
            "assert_eq!(items, vec![]);",
            "assert_eq!(vec![], items);",
            "assert_eq!(items, Vec::new());",
            "assert_eq!(items, Vec::<Entry>::new());",
            "assert_eq!(&items, &[]);",
            "assert_eq!(items.len(), 0);",
            "assert_eq!(0, items.len());",
            "assert!(items.is_empty());",
        ];
        for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
            for text in forms {
                let probe = probe(family.clone(), "items.push(5)");
                // The harness labels the assertion strong whole-object
                // evidence, so only a cap can move the result to weak.
                let test = test_with_assertions(
                    "leaves_items_empty",
                    vec![oracle(
                        text,
                        OracleKind::WholeObjectEquality,
                        OracleStrength::Strong,
                    )],
                );
                let (discriminate, strength) = reveal_evidence_with_exit(&probe, &test, true);
                assert_eq!(
                    discriminate.state,
                    StageState::Weak,
                    "{text} against {family:?} must not read exposed after a skippable push"
                );
                assert_eq!(strength, OracleStrength::Weak, "{text} against {family:?}");
                assert!(
                    discriminate.summary.contains("observation_unverified"),
                    "{text} against {family:?} must not confirm a skipped push: got `{}`",
                    discriminate.summary
                );
                // Without an earlier exit the push ran, and the canonical
                // form keeps its strength.
                if text == "assert_eq!(items, vec![]);" {
                    let (discriminate, strength) = reveal_evidence_with_exit(&probe, &test, false);
                    assert_eq!(
                        discriminate.state,
                        StageState::Yes,
                        "{text} against {family:?} must stay exposed when the push cannot be skipped"
                    );
                    assert_eq!(
                        strength,
                        OracleStrength::Strong,
                        "{text} against {family:?}"
                    );
                }
            }
            // The cap is about the empty expectation, not about the
            // early-exit owner: a non-empty equality is never capped.
            let probe = probe(family.clone(), "items.push(5)");
            let seeded = test_with_assertions(
                "logs_the_beat",
                vec![oracle(
                    "assert_eq!(items, vec![5]);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            let (discriminate, strength) = reveal_evidence_with_exit(&probe, &seeded, true);
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "a non-empty expectation against {family:?} must stay exposed"
            );
            assert_eq!(
                strength,
                OracleStrength::Strong,
                "a non-empty expectation against {family:?}"
            );
        }
    }

    #[test]
    fn seeded_collection_expectations_cap_effect_families_only_after_an_early_exit() {
        for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
            let probe = probe(family.clone(), "items.push(5)");
            let seeded = test_with_body_assertions(
                "keeps_seeded_items",
                "let mut items = vec![9];\n    record(&mut items);\n    assert_eq!(items, vec![9]);",
                vec![oracle(
                    "assert_eq!(items, vec![9]);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            let (discriminate, strength) = reveal_evidence_with_exit(&probe, &seeded, true);
            assert_eq!(
                discriminate.state,
                StageState::Weak,
                "a seeded expectation against {family:?} must not read exposed after a skippable push"
            );
            assert_eq!(strength, OracleStrength::Weak, "{family:?}");
            assert!(
                discriminate.summary.contains("observation_unverified"),
                "a seeded expectation against {family:?} must not confirm a skipped push: got `{}`",
                discriminate.summary
            );
            // Without an earlier exit the push ran and the same seeded
            // expectation keeps its strength.
            let (discriminate, strength) = reveal_evidence_with_exit(&probe, &seeded, false);
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "a seeded expectation against {family:?} must stay exposed when the push cannot be skipped"
            );
            assert_eq!(strength, OracleStrength::Strong, "{family:?}");
            // An expectation that includes the pushed value discriminates
            // the push even when the owner may exit early.
            let appended = test_with_assertions(
                "logs_seed_and_push",
                vec![oracle(
                    "assert_eq!(items, vec![9, 5]);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            let (discriminate, strength) = reveal_evidence_with_exit(&probe, &appended, true);
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "an expectation holding the pushed value against {family:?} must stay exposed"
            );
            assert_eq!(strength, OracleStrength::Strong, "{family:?}");
            // An expectation that differs from the seeded state
            // discriminates the push: the skipped push leaves vec![8].
            let differing = test_with_body_assertions(
                "expects_more_than_the_seed",
                "let mut items = vec![8];\n    record(&mut items);\n    assert_eq!(items, vec![9]);",
                vec![oracle(
                    "assert_eq!(items, vec![9]);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            let (discriminate, strength) = reveal_evidence_with_exit(&probe, &differing, true);
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "an expectation differing from the seed against {family:?} must stay exposed"
            );
            assert_eq!(strength, OracleStrength::Strong, "{family:?}");
            // Without a spelled-out seed construction, an expectation
            // that merely looks seeded keeps its credit.
            let unseeded = test_with_assertions(
                "expects_the_pushed_value",
                vec![oracle(
                    "assert_eq!(items, vec![9]);",
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            let (discriminate, strength) = reveal_evidence_with_exit(&probe, &unseeded, true);
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "an expectation with no seeded construction against {family:?} must stay exposed"
            );
            assert_eq!(strength, OracleStrength::Strong, "{family:?}");
        }
    }

    #[test]
    fn asserting_affected_collection_retains_confirmation_in_either_order() {
        let probe = probe(ProbeFamily::SideEffect, "items.push(5)");
        let actual = oracle(
            "assert_eq!(items, expected);",
            OracleKind::WholeObjectEquality,
            OracleStrength::Strong,
        );
        let wrong = oracle(
            "assert_eq!(other, expected);",
            OracleKind::WholeObjectEquality,
            OracleStrength::Strong,
        );
        for (name, assertions) in [
            ("actual_only", vec![actual.clone()]),
            ("wrong_then_actual", vec![wrong.clone(), actual.clone()]),
            ("actual_then_wrong", vec![actual.clone(), wrong.clone()]),
        ] {
            let test = test_with_assertions(name, assertions);
            let (_observe, discriminate, _related) =
                reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
            assert!(
                !discriminate.summary.contains("observation_unverified"),
                "{name} must retain the actual collection observer: got `{}`",
                discriminate.summary
            );
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "{name} must keep strong discrimination"
            );
        }

        let removed = test_with_assertions("removed_actual", vec![wrong]);
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&removed, RelationReason::DirectOwnerCall)]);
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "removing the actual observer must fail closed: got `{}`",
            discriminate.summary
        );
    }

    #[test]
    fn sibling_effect_whole_object_without_collection_identity_still_confirms() {
        // Preserve delivered CallDeletion whole-object observer behavior.
        let cache = probe(
            ProbeFamily::CallDeletion,
            "cache.insert(\"result_key\", result)",
        );
        let cache_test = test_with_assertions(
            "store_result_inserts_result_key_with_value",
            vec![oracle(
                "assert_eq!(cache.inserted, vec![\"result_key=42\".to_string()]);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&cache, &[(&cache_test, RelationReason::DirectOwnerCall)]);
        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "delivered cache.insert confirmation must stay on Part C: got `{}`",
            discriminate.summary
        );

        let probe = probe(ProbeFamily::CallDeletion, "persist_audit(record)");
        let test = test_with_assertions(
            "store_matches_expected",
            vec![oracle(
                "assert_eq!(store, expected);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "non-collection effect observers stay on the existing Part C path: got `{}`",
            discriminate.summary
        );
    }

    /// RIPR-SPEC-0240: a name-only relation stops counting once a
    /// reach-bearing relation exists, so its refused assertion cannot decide
    /// whether a gap is withheld; alone, it still counts.
    #[test]
    fn name_only_relations_stop_crediting_beside_a_reach_bearing_one() {
        let direct = test_with_assertions("direct", Vec::new());
        let named = test_with_assertions("named", Vec::new());
        let mixed = [
            (&direct, RelationReason::DirectOwnerCall),
            (&named, RelationReason::OwnerNamedTest),
        ];
        let credits = oracle_crediting_relations(&mixed);
        assert!(credits(RelationReason::DirectOwnerCall));
        assert!(!credits(RelationReason::OwnerNamedTest));
        assert!(!credits(RelationReason::WeakTokenSubstring));

        let name_only = [(&named, RelationReason::OwnerNamedTest)];
        let credits = oracle_crediting_relations(&name_only);
        assert!(credits(RelationReason::OwnerNamedTest));
        // #9169: a token-in-the-name relation never credits, even alone.
        assert!(!credits(RelationReason::WeakTokenSubstring));

        let proximity_only = [
            (&direct, RelationReason::SameTestFile),
            (&named, RelationReason::OwnerNamedTest),
        ];
        let credits = oracle_crediting_relations(&proximity_only);
        assert!(credits(RelationReason::OwnerNamedTest));
    }

    /// Runs reveal for a `tax(subtotal)` return-value probe with the owner's
    /// parameter list and a caller set, and returns the discriminate stage
    /// plus the first related row's strength.
    fn tax_reveal(
        expression: &str,
        test: &TestSummary,
        owner_parameters: &[String],
        reaches: &dyn Fn(Option<&str>, &str) -> bool,
    ) -> (StageEvidence, OracleStrength) {
        tax_reveal_with_operand(expression, test, owner_parameters, reaches, &|_, _| None)
    }

    /// [`tax_reveal`] with an expected-operand binding/constant answer.
    fn tax_reveal_with_operand(
        expression: &str,
        test: &TestSummary,
        owner_parameters: &[String],
        reaches: &dyn Fn(Option<&str>, &str) -> bool,
        operand_value: &dyn Fn(&TestSummary, &str) -> Option<String>,
    ) -> (StageEvidence, OracleStrength) {
        let probe = owned_probe(ProbeFamily::ReturnValue, expression, "tax");
        let (_, discriminate, related, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                primitive_bool_projected_result_identity: &|_, _| false,
                owner_return_pin: &|_, _| false,
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                proximity_may_reach_owner: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                owner_parameters,
                expected_reaches_owner: reaches,
                expected_operand_value: operand_value,
                effect_state_carried: &|_, _| true,
                effect_observer_identity: &|_, _| false,
                value_observer_identity: &|_, _| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                successful_push_call: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
            },
            None,
        );
        let strength = related
            .first()
            .map_or(OracleStrength::None, |row| row.oracle_strength.clone());
        (discriminate, strength)
    }

    fn exact(text: &str) -> OracleFact {
        oracle(text, OracleKind::ExactValue, OracleStrength::Strong)
    }

    /// #5830: `subtotal` names `tax`'s parameter. A test of the unrelated
    /// `subtotal` function shares the word, not the binding, so it cannot
    /// confirm that it observes `tax`'s return value.
    #[test]
    fn owner_parameter_name_confirms_only_in_an_assertion_calling_the_owner() {
        let params = vec!["subtotal".to_string()];
        let unrelated = test_with_assertions(
            "subtotal_multiplies",
            vec![exact("assert_eq!(subtotal(3, 5), 15);")],
        );
        let (discriminate, _) =
            tax_reveal("subtotal * 8 / 1000", &unrelated, &params, &|_, _| false);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{}",
            discriminate.summary
        );

        let calling = test_with_assertions(
            "tax_of_subtotal",
            vec![exact("assert_eq!(tax(subtotal), 24);")],
        );
        let (discriminate, _) = tax_reveal("subtotal * 8 / 1000", &calling, &params, &|_, _| false);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );

        // A test `let` bound from an owner call holds the owner's result,
        // so naming it confirms whatever the binding is called.
        let bound = test_with_body_assertions(
            "bound_tax",
            "let subtotal = tax(300);\nassert_eq!(subtotal, 24);",
            vec![exact("assert_eq!(subtotal, 24);")],
        );
        // The indexed bound-result pin is an explicit precondition in this
        // matching-unit harness. The workspace integration independently tests
        // genuine bound-result production and shadow/discard refusals.
        let bound_probe = owned_probe(ProbeFamily::ReturnValue, "subtotal * 8 / 1000", "tax");
        let discriminate =
            discriminate_with_owner_pin(&bound_probe, &bound_probe.expression, &bound, true);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );

        // Missing parameter metadata cannot turn the unrelated subtotal oracle
        // into a read of tax's result (#12010).
        let (discriminate, _) = tax_reveal("subtotal * 8 / 1000", &unrelated, &[], &|_, _| false);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{}",
            discriminate.summary
        );
    }

    /// #5830: a numeric literal in the changed expression matches any test
    /// input of the same number; only an assertion calling the owner counts.
    #[test]
    fn numeric_literal_token_confirms_only_in_an_assertion_calling_the_owner() {
        let unrelated = test_with_assertions(
            "subtotal_multiplies",
            vec![exact("assert_eq!(subtotal(3, 100), 300);")],
        );
        let (discriminate, _) = tax_reveal("amount * 8 / 100", &unrelated, &[], &|_, _| false);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{}",
            discriminate.summary
        );

        let calling = test_with_assertions("tax_of_100", vec![exact("assert_eq!(tax(100), 8);")]);
        let (discriminate, _) = tax_reveal("amount * 8 / 100", &calling, &[], &|_, _| false);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );
    }

    #[test]
    fn discarded_owner_result_cannot_confirm_an_unrelated_wildcard_assertion() {
        let assertion = "assert_eq!(matches!(Some(100), Some(_)), true);";
        let discarded = test_with_body_assertions(
            "discarded_tax",
            &format!("let _ = tax(100); {assertion}"),
            vec![exact(assertion)],
        );
        let (discriminate, _) = tax_reveal("amount * 8 / 100", &discarded, &[], &|_, _| false);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{}",
            discriminate.summary
        );
        assert!(discriminate.summary.contains("observation_unverified"));

        // A named underscore binding can carry a real owner result. A
        // discarded call's type annotation cannot shadow that result either.
        for (body, assertion) in [
            (
                "let _amount = tax(1250); assert_eq!(_amount, 100);",
                "assert_eq!(_amount, 100);",
            ),
            (
                "let amount = tax(1250); let _: amount = tax(2500); assert_eq!(amount, 100);",
                "assert_eq!(amount, 100);",
            ),
        ] {
            let bound = test_with_body_assertions("bound_tax", body, vec![exact(assertion)]);
            let (discriminate, _) = tax_reveal("amount * 8 / 100", &bound, &[], &|_, _| false);
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "{}",
                discriminate.summary
            );
        }
    }

    /// RIPR-SPEC-0035 / #5830: the expected side `subtotal + tax(subtotal)`
    /// calls the owner and the actual side `invoice(..)` reaches it, so both
    /// sides move together and the equality pins nothing about `tax`.
    #[test]
    fn self_computed_expected_value_is_weak_and_unconfirmed() {
        let params = vec!["subtotal".to_string()];
        let test = test_with_assertions(
            "invoice_adds_tax",
            vec![exact(
                "assert_eq!(invoice(3, 100), subtotal + tax(subtotal));",
            )],
        );
        let (discriminate, strength) =
            tax_reveal("subtotal * 8 / 1000", &test, &params, &|_, name| {
                name == "invoice"
            });
        assert_eq!(strength, OracleStrength::Weak);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{}",
            discriminate.summary
        );

        // The same assertion against an `invoice` that never calls `tax`
        // keeps its oracle strength. Without a producer pin, this non-whole
        // comparison still has no established owner-result identity.
        let (discriminate, strength) =
            tax_reveal("subtotal * 8 / 1000", &test, &params, &|_, _| false);
        assert_eq!(strength, OracleStrength::Strong);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{}",
            discriminate.summary
        );
    }

    /// #13037: `assert_eq!(RATE, RATE.clone())` names the changed constant,
    /// so before this rule its token confirmed observation at full strength,
    /// yet it compares a value with a copy of itself, which passes for any
    /// value with reflexive equality. Neither side calls the owner, so the #5830 self-computed
    /// reading does not apply. The row is capped at weak and observation
    /// stays unconfirmed. The control compares the same constant with an
    /// independent literal and keeps its credit.
    #[test]
    fn comparison_with_own_copy_is_weak_and_unconfirmed() {
        let params = vec!["subtotal".to_string()];
        for text in [
            "assert_eq!(RATE, RATE.clone());",
            "assert_eq!(&RATE.to_owned(), &RATE);",
        ] {
            let test = test_with_assertions("rate_is_itself", vec![exact(text)]);
            let (discriminate, strength) =
                tax_reveal("subtotal * RATE", &test, &params, &|_, _| false);
            assert_eq!(strength, OracleStrength::Weak, "{text}");
            assert_eq!(
                discriminate.state,
                StageState::Weak,
                "{text}: {}",
                discriminate.summary
            );
        }
        let test = test_with_assertions("rate_is_pinned", vec![exact("assert_eq!(RATE, 8);")]);
        let (discriminate, strength) = tax_reveal("subtotal * RATE", &test, &params, &|_, _| false);
        assert_eq!(strength, OracleStrength::Strong);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );
        assert!(compares_value_with_its_own_copy(
            "assert_eq!(b.0, b.0.clone());"
        ));
        assert!(compares_value_with_its_own_copy(
            "assert!(&v.to_vec() == &v);"
        ));
        assert!(!compares_value_with_its_own_copy(
            "assert_eq!(b.0, c.0.clone());"
        ));
        assert!(!compares_value_with_its_own_copy(
            "assert_eq!(b.0.len(), 1);"
        ));
        // Review of #16154: only a stable place read is a self-comparison.
        // A call runs twice and may observe state; literals keep their
        // spaces; an index or operator is not a place.
        assert!(compares_value_with_its_own_copy(
            "assert_eq!(cfg . limits.max, &cfg.limits.max.to_owned());"
        ));
        for distinct in [
            "assert_eq!(counter.next(), counter.next().clone());",
            "assert_eq!(render(\"a b\"), render(\"ab\").clone());",
            "assert_eq!(render(\"ab\"), render(\"ab\").clone());",
            "assert_eq!(v[0], v[0].clone());",
            "assert_eq!(a + b, (a + b).clone());",
            "assert_eq!(b.0.len(), b.0.clone().len());",
            "assert_eq!(&mut x, &mut x.clone());",
            "assert_eq![b.0, c.0.clone()];",
        ] {
            assert!(!compares_value_with_its_own_copy(distinct), "{distinct}");
        }
        // Devin review of #16154: other macro delimiters and spaced copy
        // calls are the same self-comparison.
        for same in [
            "assert_eq![b.0, b.0.clone()];",
            "assert_eq!{b.0, b.0.clone()};",
            "debug_assert_eq![b.0, b.0.clone()]",
            "assert_eq!(b.0, b.0.clone ());",
            "assert_eq!(b.0, b.0 .clone());",
        ] {
            assert!(compares_value_with_its_own_copy(same), "{same}");
        }
        // A self-comparison beside an independent pin in the same test does
        // not cost that pin its credit: the discriminator stage reads the
        // strongest row. (The helper's `strength` is the first row's.)
        let test = test_with_assertions(
            "rate_is_itself_and_pinned",
            vec![
                exact("assert_eq!(RATE, RATE.clone());"),
                exact("assert_eq!(RATE, 8);"),
            ],
        );
        let (discriminate, first_row) =
            tax_reveal("subtotal * RATE", &test, &params, &|_, _| false);
        assert_eq!(first_row, OracleStrength::Weak);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );
    }

    #[test]
    fn expected_operand_holding_an_owner_value_is_weak_and_unconfirmed() {
        // RIPR-SPEC-0035: `RATE` is the changed token, so the assertion
        // matches the probe; `EXPECTED` holds `tax(RATE)` through a constant,
        // so the equality compares the owner with itself.
        let params = vec!["subtotal".to_string()];
        let test = test_with_assertions(
            "tax_matches_the_table",
            vec![exact("assert_eq!(tax(RATE), EXPECTED);")],
        );
        let value = |_: &TestSummary, operand: &str| {
            (operand.trim() == "EXPECTED").then(|| "tax(RATE)".to_string())
        };
        let (discriminate, strength) =
            tax_reveal_with_operand("subtotal * RATE", &test, &params, &|_, _| false, &value);
        assert_eq!(strength, OracleStrength::Weak);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{}",
            discriminate.summary
        );
        // An independent expected value keeps its credit.
        let (discriminate, strength) = tax_reveal("subtotal * RATE", &test, &params, &|_, _| false);
        assert_eq!(strength, OracleStrength::Strong);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );
        let held = |value: &'static str| {
            move |operand: &str| (operand.trim() == "EXPECTED").then(|| value.to_string())
        };
        // Only the side that does not call the owner is asked about, and
        // both sides calling the owner is the existing rule's.
        assert!(expected_operand_bound_to_owner(
            "assert!(EXPECTED == tax(RATE));",
            "tax",
            false,
            &held("tax(RATE)")
        ));
        assert!(expected_operand_bound_to_owner(
            "assert_eq!(tax(4), EXPECTED);",
            "tax",
            false,
            &held("crate::tax(2)")
        ));
        assert!(!expected_operand_bound_to_owner(
            "assert_eq!(tax(RATE), tax(RATE));",
            "tax",
            false,
            &|_| Some("tax(RATE)".to_string())
        ));
        assert!(!expected_operand_bound_to_owner(
            "assert_eq!(EXPECTED, OTHER);",
            "tax",
            false,
            &|_| Some("tax(RATE)".to_string())
        ));
        // A value that differs outside its owner calls, or never calls the
        // owner (a struct literal, a macro, a field), still pins the owner,
        // as the same value written in place would.
        for value in [
            "tax(RATE) * 2",
            "v.tax()",
            "Other::tax(RATE)",
            "Expected { tax: 3 }",
            "tax!(RATE)",
            "fixture.tax",
            "12",
        ] {
            assert!(
                !expected_operand_bound_to_owner(
                    "assert_eq!(cart.tax(), EXPECTED);",
                    "tax",
                    false,
                    &held(value)
                ),
                "{value}"
            );
        }
        assert!(!expected_operand_bound_to_owner(
            "assert_eq!(tax(RATE), EXPECTED);",
            "tax",
            false,
            &|_| None
        ));
    }

    // #9329: a receiver call of the owner's name is not a call of a free
    // owner (`expected.to_string()` beside a free `to_string(..)`), but it
    // still is for a method owner.
    #[test]
    fn a_receiver_call_of_a_free_owners_name_is_not_a_call_of_the_owner() {
        let reaches = |_: Option<&str>, name: &str| name == "to_string_as";
        let text = "assert_eq!(expected.to_string(), b.to_string_as(si));";
        assert!(expected_computed_through_owner(
            text,
            "to_string",
            false,
            &reaches
        ));
        assert!(!expected_computed_through_owner(
            text,
            "to_string",
            true,
            &reaches
        ));
        assert!(!expected_operand_bound_to_owner(
            "assert_eq!(expected.to_string(), got);",
            "to_string",
            true,
            &|_| Some("x.to_string()".to_string())
        ));
        // A direct call of the free owner still counts.
        assert!(expected_computed_through_owner(
            "assert_eq!(to_string(1, true), b.to_string_as(si));",
            "to_string",
            true,
            &reaches
        ));
    }

    #[test]
    fn expected_computed_through_owner_reads_either_side_and_masks_strings() {
        let reaches = |_: Option<&str>, name: &str| name == "invoice";
        assert!(expected_computed_through_owner(
            "assert_eq!(sub + tax(sub), invoice(3, 100));",
            "tax",
            false,
            &reaches
        ));
        assert!(expected_computed_through_owner(
            "assert_eq!(cart.invoice(3), tax(300) + 300);",
            "tax",
            false,
            &reaches
        ));
        // A literal expected value is independent of the owner.
        assert!(!expected_computed_through_owner(
            "assert_eq!(tax(300), 24);",
            "tax",
            false,
            &reaches
        ));
        // `tax(` inside a message string is not a call.
        assert!(!expected_computed_through_owner(
            "assert_eq!(invoice(3, 100), 324, \"tax(sub)\");",
            "tax",
            false,
            &reaches
        ));
        // The same owner call on both sides holds whatever it returns.
        assert!(expected_computed_through_owner(
            "assert_eq!(tax(250), tax(250));",
            "tax",
            false,
            &|_: Option<&str>, _: &str| false
        ));
        // Different owner-dependent expressions can pin the owner's value:
        // this passes only when `tax(250)` is 8.
        assert!(!expected_computed_through_owner(
            "assert_eq!(tax(250) * 2, tax(250) + 8);",
            "tax",
            false,
            &|_: Option<&str>, _: &str| false
        ));
        // Reordering, grouping and a path prefix leave the sides equal.
        for text in [
            "assert_eq!(tax(250) * 2, 2 * tax(250));",
            "assert_eq!((tax(250)), tax(250));",
            "assert_eq!(crate::tax(250), tax(250u64));",
            "assert_eq!(tax(250) /* same */, tax(250));",
        ] {
            assert!(
                expected_computed_through_owner(text, "tax", false, &|_: Option<&str>, _: &str| {
                    false
                }),
                "{text}"
            );
        }
        // Different code around the owner keeps strength.
        assert!(!expected_computed_through_owner(
            "assert_eq!(tax(250) + base, tax(250) + other);",
            "tax",
            false,
            &|_: Option<&str>, _: &str| false
        ));
        // Inequality is never strong in the first place.
        assert!(!expected_computed_through_owner(
            "assert_ne!(invoice(3, 100), tax(300));",
            "tax",
            false,
            &reaches
        ));
        // RIPR-SPEC-0197: `assert!(a == b)` and an Err-return guard twin
        // compare the same operands an `assert_eq!` would.
        for text in [
            "assert!(sub + tax(sub) == invoice(3, 100));",
            "if invoice(3, 100) != sub + tax(sub) { return Err(..) }",
            // An `assert_eq!` spelled in a message, comment or guard body
            // does not switch the reader away from the compared operands.
            "assert!(tax(300) == invoice(3, 100) - 300, \"assert_eq! equivalent\");",
            "if tax(300) != invoice(3, 100) - 300 {\n    // was assert_eq!(tax(300), 24)\n    return Err(..)\n}",
        ] {
            assert!(
                expected_computed_through_owner(text, "tax", false, &reaches),
                "{text}"
            );
        }
        for text in [
            "assert!(tax(300) == 24);",
            "if tax(300) != 24 { return Err(..) }",
            "assert!(tax(300) >= invoice(3, 100));",
        ] {
            assert!(
                !expected_computed_through_owner(text, "tax", false, &reaches),
                "{text}"
            );
        }
        assert_eq!(constructed_field_name("storage,"), Some("storage"));
        assert_eq!(
            constructed_field_name("total_cents: shipping + subtotal,"),
            Some("total_cents")
        );
        assert_eq!(constructed_field_name("Storage::Local"), None);
        assert_eq!(
            called_names("a.tax(1) + vec![x] + Tax::new::<u8>(2) + taxes (3)"),
            vec!["tax", "new", "taxes"]
        );
    }

    /// #14562: the field rule applies only to an owner that returns a plain
    /// named record it builds.
    #[test]
    fn only_an_owner_returning_a_built_record_takes_the_field_rule() {
        for body in [
            "fn opts(n: u32) -> Opts {\n    Opts {\n        big: n >= 10,\n    }\n}",
            "fn new(n: u32) -> Self {\n    Self { big: n >= 10 }\n}",
            "fn opts(n: u32) -> crate::cfg::Opts where u32: Copy {\n    let o = Opts { big: n >= 10 };\n    o\n}",
        ] {
            assert!(owner_returns_record(body), "{body}");
        }
        for body in [
            "fn is_big(n: u32) -> bool {\n    let o = Opts { big: n >= 10 };\n    o.big\n}",
            "fn all(n: u32) -> Vec<Opts> {\n    vec![Opts { big: n >= 10 }]\n}",
            "fn opts(n: u32) -> Option<Opts> {\n    Some(Opts { big: n >= 10 })\n}",
            "fn opts(n: u32) -> &Opts {\n    todo!()\n}",
            "fn render(n: u32) -> String {\n    Cfg { verbose: n > 1 }.render()\n}",
            "fn opts(n: u32) -> Opts {\n    build(n >= 10)\n}",
            "fn set(&mut self, n: u32) {\n    self.o = Opts { big: n >= 10 };\n}",
        ] {
            assert!(!owner_returns_record(body), "{body}");
        }
    }

    /// #14562: only a line that is exactly `name: <predicate>` (optional
    /// comma) names the record field a predicate sets.
    #[test]
    fn only_a_field_initializer_line_names_the_predicate_record_field() {
        assert_eq!(
            predicate_initialized_field("        big: n >= 10,", "n >= 10"),
            Some("big")
        );
        assert_eq!(
            predicate_initialized_field(
                "verbose: flag == \"-v\" || flag == \"--verbose\"",
                "flag == \"-v\" || flag == \"--verbose\""
            ),
            Some("verbose")
        );
        for (line, expression) in [
            ("big: n >= 10 && strict,", "n >= 10"),
            ("let big: bool = n >= 10;", "n >= 10"),
            ("Kind::Big => n >= 10,", "n >= 10"),
            ("n >= 10", "n >= 10"),
            ("0: n >= 10,", "n >= 10"),
            ("std::big: n >= 10,", "n >= 10"),
            ("big: n >= 10,", "n > 10"),
        ] {
            assert_eq!(
                predicate_initialized_field(line, expression),
                None,
                "{line}"
            );
        }
    }

    /// #5830 review: a type-qualified expected-side call (`Money::new(8)`)
    /// reaches the owner only through that type's function. A same-named
    /// `Invoice::new` that calls the owner leaves a genuine pin strong.
    #[test]
    fn a_type_qualified_expected_call_reaches_only_through_its_own_type() {
        let reaches =
            |ty: Option<&str>, name: &str| name == "new" && ty.is_none_or(|ty| ty == "Invoice");
        assert!(!expected_computed_through_owner(
            "assert_eq!(tax(100), Money::new(8));",
            "tax",
            false,
            &reaches
        ));
        assert!(expected_computed_through_owner(
            "assert_eq!(tax(100), Invoice::new(100).tax);",
            "tax",
            false,
            &reaches
        ));
        // A method or `Self::` call names no type, so it matches by name.
        assert!(expected_computed_through_owner(
            "assert_eq!(tax(100), cart.new(100));",
            "tax",
            false,
            &reaches
        ));
        assert_eq!(
            called_paths("Money::new(8) + crate::fees::Invoice::new(1) + Self::new(2) + new(3)"),
            vec![
                (Some("Money".to_string()), "new".to_string()),
                (Some("Invoice".to_string()), "new".to_string()),
                (None, "new".to_string()),
                (None, "new".to_string()),
            ]
        );
    }

    /// #7062: a non-ASCII module or function name used to abort
    /// `called_paths` (`rfind(..) + 1` inside `ó`) or be read as the
    /// ASCII tail (`dulo`). ASCII paths are the no-change control.
    #[test]
    fn called_paths_reads_non_ascii_identifiers_on_char_boundaries() {
        assert_eq!(
            called_paths("crate::módulo::render(2)"),
            vec![(None, "render".to_string())]
        );
        assert_eq!(
            called_names("módulo(2) + función(1)"),
            vec!["módulo".to_string(), "función".to_string()]
        );
        assert_eq!(
            called_paths("Módulo::new(8)"),
            vec![(Some("Módulo".to_string()), "new".to_string())]
        );
        assert_eq!(
            called_paths("crate::a::render(2) + Money::new(8)"),
            vec![
                (None, "render".to_string()),
                (Some("Money".to_string()), "new".to_string()),
            ]
        );
    }

    /// An unrelated `let` before the binding's own `let` must not stop the
    /// initializer scan (#7683 review).
    #[test]
    fn binding_initializer_scan_skips_unrelated_lets() {
        let body =
            "let x = 1; let mut other = Inventory::seeded(); let mut stock = Ledger::seeded();";
        assert!(owner_call_binding_init_names_impl_type(
            body, "stock", "Ledger"
        ));
        assert!(!owner_call_binding_init_names_impl_type(
            body,
            "stock",
            "Inventory"
        ));
        assert!(owner_call_binding_init_names_impl_type(
            body,
            "other",
            "Inventory"
        ));
    }

    /// #14089: a char-predicate scan found a multibyte char and the next
    /// slice started one byte later, inside it.
    #[test]
    fn a_macro_or_receiver_named_with_a_multibyte_mark_fails_closed() {
        // `क्` ends in U+094D, a virama: it continues an identifier but is not
        // alphanumeric, and is three bytes wide.
        // A nested macro that is not `vec!`/`format!` may write the binding.
        assert!(!plain_assertion_or_unrelated(
            "assert!(क्!(order.items))",
            "order"
        ));
        assert!(plain_assertion_or_unrelated(
            "assert_eq!(order.items, vec![1])",
            "order"
        ));
        // A call on another receiver counts, whatever its spelling.
        assert!(owner_called_on_other_receiver(
            "fn t() { क्.add(1); }",
            "order",
            "add"
        ));
        // A mark inside the receiver keeps it whole: `क्order` is not `order`.
        assert!(owner_called_on_other_receiver(
            "fn t() { क्order.add(1); }",
            "order",
            "add"
        ));
        assert!(!owner_called_on_other_receiver(
            "fn t() { order.add(1); }",
            "order",
            "add"
        ));
    }
}

#[cfg(test)]
mod exact_assertion_currentness_tests;
