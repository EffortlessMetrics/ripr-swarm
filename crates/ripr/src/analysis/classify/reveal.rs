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
use super::effect_carrier::EffectObservation;
use super::owner_value_sink::{
    OwnerValueFlow, bool_field_assertion, owner_field_value_credit_flow, owner_field_value_flow,
    owner_record_read_masked_anywhere,
};
use super::propagation_witness::{
    FieldCollectionRead, assertion_field_collection_reads, assertion_keyed_getter_reads,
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

/// #20124: see [`ReturnOracleAdmission::arm_float_change`].
pub(in crate::analysis) type ArmFloatAdmission<'a> = (
    &'a super::ArmFloatChange,
    &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
);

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
    /// #17998: the changed owner is a module-level free function, which
    /// receiver-call syntax (`other.owner(..)`) can never reach. Binding an
    /// asserted value to the owner then requires a bare or module-qualified
    /// call.
    pub(in crate::analysis) owner_is_free_function: bool,
    pub(in crate::analysis) owner_return_pin: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// #19602: agreeing literal operands on an operator call withhold both
    /// the owner pin and constructor-name token confirmation (rule 6).
    pub(in crate::analysis) agreeing_tuple_token_withhold:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// RIPR-SPEC-0197 (#19534): the verified same-file tolerance macro calls
    /// of a test that the owner pin admits, already graded as the exact pin
    /// they are read as. Everything else a tolerance call is stays unlisted.
    pub(in crate::analysis) tolerance_pins: &'a dyn Fn(&TestSummary) -> Vec<OracleFact>,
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
    /// #18943: whether a test related only by file or module calls the
    /// owner or an indexed function with a name path to it (a same-file
    /// helper or wrapper). Narrower than `proximity_may_reach_owner`: an
    /// unindexed lower-case call (`units.len()`) and a blind name walk do
    /// not count. Such a test keeps its constant-token confirmation.
    pub(in crate::analysis) proximity_calls_owner_reaching: &'a dyn Fn(&TestSummary) -> bool,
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
    /// #17875: whether every call of the owner's name in this assertion (and
    /// in the single initializer of each local it reads) is a method call on
    /// a value of another workspace type with its own method of that name
    /// (`OwnerReach::assertion_reads_other_receiver_method`). The assertion
    /// then reads that method's result, not the owner's.
    pub(in crate::analysis) assertion_reads_other_receiver_method:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// #15476: whether the spelled function path, called in this assertion, is
    /// a free function whose result is a pure function of its primitive
    /// arguments (`TransitiveReachIndex::assertion_calls_closed_constant`).
    /// An unconditional assertion that compares only such calls on literal
    /// arguments computes a constant, so reveal drops it the way it drops a
    /// literal-only assertion (#14968).
    pub(in crate::analysis) closed_constant_call:
        &'a dyn Fn(&TestSummary, &OracleFact, &str) -> bool,
    /// #20124: the changed arm's old and new float results, when the arm
    /// is the owner's only change and its match the owner's returned tail.
    /// An exact pin of the owner call against a float equal to neither
    /// cannot confirm the arm, whatever input selects it.
    /// The closure says whether the test's `assert_eq!` is the standard one.
    pub(in crate::analysis) arm_float_change: Option<ArmFloatAdmission<'a>>,
    /// Names the changed owner's signature binds. A test can never hold
    /// the owner's parameter, so for a value probe a shared parameter name
    /// confirms observation only in an assertion that calls the owner
    /// (#5830: `subtotal` in `tax(subtotal)` matched an unrelated
    /// `subtotal(3, 100)` test).
    pub(in crate::analysis) owner_parameters: &'a [String],
    /// #20413: variants spelled on the result side of the changed match arm
    /// that the owner also yields outside it
    /// ([`super::arm_selection::shared_result_variants`]). Such a name in an
    /// assertion does not say this arm ran, so it confirms nothing.
    pub(in crate::analysis) arm_result_variants_shared: &'a [String],
    /// #17066: whether the test's own file declares the bare one-argument
    /// helper `(test, name)` and its body never reads the parameter
    /// (`owner_value_sink::helper_ignores_its_argument`). An owner call passed
    /// to such a helper is masked for a predicate probe.
    pub(in crate::analysis) owner_value_helper_ignores_argument:
        &'a dyn Fn(&TestSummary, &str) -> bool,
    /// #17872: whether this assertion compares the owner's result only
    /// through arithmetic that folds to one value on the baseline and on the
    /// change (`test_grip_evidence::asserted_operand_collapses_change`), so
    /// relative to this probe it is masked like a discarded call.
    pub(in crate::analysis) asserted_operand_collapses_change:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// #18183: whether this assertion is a boolean integer sign test of the
    /// owner's result whose both-versions fold differs
    /// (`test_grip_evidence::asserted_operand_separates_change`), so the
    /// lexical relational reading rises to an exact one.
    pub(in crate::analysis) asserted_operand_separates_change:
        &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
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
    /// for whole-record equalities of effect probes.
    pub(in crate::analysis) effect_state_carried:
        &'a dyn Fn(&TestSummary, &OracleFact) -> EffectObservation,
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
    /// #18003: every same-crate function body (free or associated) with the
    /// given name (`Type::name` limits it to that type's associated
    /// functions); empty when the crate declares none.
    pub(in crate::analysis) callee_bodies: &'a dyn Fn(&str) -> Vec<String>,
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
    /// #18663: whether the test's every owner call provably runs the changed
    /// unconditional `return Err(..)` line: the line is the first statement
    /// of a readable integer-comparison `if` that is a top-level statement of
    /// the owner, nothing before it can leave the owner, and each owner call's
    /// literal input makes the condition true. Such an input returns the old
    /// line's variant on the old code and the new line's on the new code, so
    /// a pin of the old variant passes before and fails after. Unknown or
    /// undecidable is false.
    pub(in crate::analysis) removed_exit_entered: &'a dyn Fn(&TestSummary) -> bool,
    /// #16227: an owner-established non-reflexive or hand-written-equality
    /// authority admits this copy self-comparison for the current probe.
    pub(in crate::analysis) self_copy_comparison_admitted:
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
            owner_is_free_function: false,
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            closed_constant_call,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            effect_observer_identity: &|_, _| false,
            value_observer_identity: identity,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            successful_push_call: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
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
            owner_is_free_function: false,
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            assertion_admitted: &|_, _| true,
            sibling_exclusion_admitted: &|_, _| true,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            effect_observer_identity: &|_, _| false,
            value_observer_identity: &|_, _| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            successful_push_call: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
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
            owner_is_free_function: false,
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            proximity_may_reach_owner,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function,
            assertion_reads_other_receiver_method: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            effect_observer_identity: &|_, _| false,
            value_observer_identity: &|_, _| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            successful_push_call: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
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
        &|_, _| false,
        &|_, _, _| true,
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
    fresh_field_projection: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    collection_binding_reaches: &dyn Fn(&TestSummary, &OracleFact, &str) -> bool,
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
        fresh_field_projection,
        collection_binding_reaches,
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
    } else if analysis.observation_unverified && analysis.proximity_token_withheld {
        StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            PROXIMITY_TOKEN_CONFIRMATION_WITHHELD,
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

/// #18943: the wording when a same-file test's assertion shares a name (a
/// crate constant) with the changed return expression but calls nothing that
/// reaches the function.
const PROXIMITY_TOKEN_CONFIRMATION_WITHHELD: &str = "Discriminator unconfirmed: the only assertion naming the changed expression's items is in a test that only shares this function's file or module and calls nothing that reaches it; a shared constant name does not show the assertion observes the function's result (observation_unverified)";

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
    /// #18943: a test related only by file or module matched an assertion but
    /// its shared token could not confirm a return value, because another
    /// related test reaches the owner by a call.
    proximity_token_withheld: bool,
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
    match assertion.kind {
        OracleKind::MockExpectation | OracleKind::Snapshot => true,
        // Only an equality compares operands; a mock's braced `returning`
        // closure is not a compared value.
        OracleKind::WholeObjectEquality => !compares_block_expression(&assertion.text),
        _ => false,
    }
}

/// #18413: whether the assertion holds a block, `if`, `match` or similar
/// control-flow expression anywhere (`assert_eq!(c.items, { make_bag(20).items })`,
/// `(if .. { .. } else { .. })`, `Vec::from({ .. })`). The extractor reads such
/// a side as a whole-object operand, but ripr does not follow the values a
/// block builds, so it may run the owner out of sight and the equality cannot
/// confirm an effect. The scan covers the whole masked assertion, not only the
/// split sides, so a macro the side splitter does not know
/// (`debug_assert_eq!`, `pretty_assertions::assert_eq!`) or a generic comma
/// (`collect::<HashMap<_, _>>()`) cannot hide a block. A brace that follows an
/// identifier or path (`Bag { items: .. }`, a struct literal) is not a block;
/// a brace-delimited macro (`vec!{ .. }`) counts as one, since its body is not
/// followed either. Strings and comments are masked first. A braced closure
/// body (`map(|x| { *x })`), a block in a custom message argument and a
/// generic struct literal (`W::<u8> { .. }`) also count: a syntactic
/// over-narrowing that never credits.
fn compares_block_expression(assertion_text: &str) -> bool {
    side_holds_block_expression(&mask_comments_and_strings(assertion_text))
}

fn side_holds_block_expression(side: &str) -> bool {
    let opens_block = side.char_indices().any(|(at, ch)| {
        ch == '{'
            && side[..at]
                .trim_end()
                .chars()
                .next_back()
                .is_none_or(|before| !twin_ident(before))
    });
    opens_block
        || twin_tokens(side).iter().any(|&(from, to)| {
            matches!(
                &side[from..to],
                "if" | "match" | "unsafe" | "loop" | "while" | "for" | "move" | "async" | "const"
            )
        })
}

fn collection_observer_confirms(
    expression: &str,
    binding_reaches: &dyn Fn(&TestSummary, &OracleFact, &str) -> bool,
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
    ) && binding_reaches(test, assertion, receiver)
}

/// #19097: whether a side of a whole-collection comparison may have been
/// written by the owner out of sight, so the comparison cannot tell the
/// changed write apart: two equivalent owner-fed histories, a side built by
/// chaining the owner, or an operand (inline helper call, wrapper call or
/// struct-literal field initialiser) or binding that ripr cannot show is
/// independent of the owner. Shared by the field-collection read and the
/// whole-object effect observer, so neither credits what the other refuses.
fn field_collection_compared_side_owner_dependent(
    path: &str,
    reads: &[FieldCollectionRead],
    owner: OwnerCall<'_>,
    test: &TestSummary,
    assertion: &OracleFact,
    getter_reads_field: &dyn Fn(&str, &str, &str) -> bool,
    callee_bodies: &dyn Fn(&str) -> Vec<String>,
) -> bool {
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
    for read in reads {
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
    // A whole receiver compared as one value (`assert_eq!(c, Bag { .. })`)
    // carries the written field too; its other side is judged the same way.
    let operands = assertion_comparison_operands(&assertion.text);
    for side in operands.iter().flatten() {
        let side = side.trim();
        let side = side.strip_prefix('&').map_or(side, str::trim);
        if whole_binding_operand(side)
            && owner_call_reaches_read_unrewritten(
                test,
                side,
                owner.name(),
                assertion.line,
                None,
                path,
                owner.impl_type(),
            )
        {
            owner_fed.entry(side).or_insert(None);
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
        return true;
    }
    // #18003: a compared side built through a helper, builder, alias,
    // reassignment or any other construction ripr cannot show is independent
    // of the owner may have run the owner out of sight, so the comparison
    // cannot be credited.
    if !owner_fed.is_empty() {
        let independence = TwinIndependence {
            test,
            assertion_text: &assertion.text,
            owner: owner.name(),
            path,
            read_line: assertion.line,
            callee_bodies,
            owner_fed: &owner_fed,
            body_cache: std::cell::RefCell::new(std::collections::BTreeMap::new()),
            visiting: std::cell::RefCell::new(Vec::new()),
        };
        if let Some([left, right]) = operands {
            let owner_side = |side: &str| {
                let bare = side.trim();
                let bare = bare.strip_prefix('&').map_or(bare, str::trim);
                (whole_binding_operand(bare) && owner_fed.get(bare) == Some(&None))
                    || super::propagation_witness::whole_collection_read(side, path).is_some_and(
                        |read| {
                            owner_fed.get(read.binding.as_str()) == Some(&read.getter.as_deref())
                        },
                    )
                    || (super::propagation_witness::reads_only_count(side)
                        && super::propagation_witness::subject_field_collection_read(side, path)
                            .is_some_and(|read| {
                                owner_fed.get(read.binding.as_str())
                                    == Some(&read.getter.as_deref())
                            }))
            };
            // A plain field read of another binding (`d.items`) is judged
            // below by that binding's own history, which sees a rewrite after
            // the owner (`d.items.clear(); d.items.push(20)`); only an inline
            // or bare-local operand needs the expression check.
            let binding_read = |side: &str| {
                super::propagation_witness::whole_collection_read(side, path)
                    .is_some_and(|read| reads.iter().any(|seen| seen.binding == read.binding))
            };
            let owner_other = match (owner_side(left), owner_side(right)) {
                (true, false) => Some((left, right)),
                (false, true) => Some((right, left)),
                _ => None,
            }
            .filter(|(_, other)| !binding_read(other));
            // #19093 / #19658: a `.len()` compare whose expected side reaches
            // the owner through a helper, block or `if` is refused wherever it
            // sits; the count read is not a rewrite, so a later pin that tells
            // the versions apart keeps its own credit.
            if owner_other
                .is_some_and(|(_, other)| !independence.compared_operand_independent(other))
            {
                return true;
            }
        }
        if reads
            .iter()
            .filter(|read| !owner_fed.contains_key(read.binding.as_str()))
            .any(|read| !independence.binding_independent(read.binding.as_str(), 0))
        {
            return true;
        }
    }
    owner_fed.len() > 1
        && equivalent_owner_histories(
            test,
            &owner_fed,
            path,
            assertion.line,
            ErasableSetup {
                owner: owner.name(),
                callee_bodies,
            },
        )
}

/// How the owner-fed reads of an assertion are taken: whether a count-only
/// read (`.len()`) and an appending write's first-element read are kept, as
/// the probe's family and write shape decide.
#[derive(Clone, Copy)]
struct FieldReadMode {
    count_reads: bool,
    append_write: bool,
}

/// #19582: the same refusal as `field_collection_compared_side_owner_dependent`
/// for an equality whose two operands are both wrapped in the same
/// value-preserving form (`format!("{:?}", c.items)` against
/// `format!("{:?}", make_bag(20).items)`, or `c.items.as_slice()` against
/// `make_bag(20).items.as_slice()`). The wrapper hides the field read from
/// `assertion_field_collection_reads`, so the compared sides are judged as the
/// unwrapped operands. Only a refusal is added here: an assertion that is not a
/// two-sided equality wrapped identically on both sides is left to the plain
/// check, and the plain verdict of the unwrapped operands decides the rest.
fn field_collection_wrapped_side_owner_dependent(
    path: &str,
    mode: FieldReadMode,
    owner: OwnerCall<'_>,
    test: &TestSummary,
    assertion: &OracleFact,
    getter_reads_field: &dyn Fn(&str, &str, &str) -> bool,
    callee_bodies: &dyn Fn(&str) -> Vec<String>,
) -> bool {
    // #19658: an expected value bound to a local first
    // (`let exp = format!("{:?}", make_bag(20).items);`) is read in place.
    let Some(text) = unwrap_identically_wrapped_equality(&assertion.text).or_else(|| {
        bound_wrapped_operand::inline_bound_operand(&assertion.text, &test.body)
            .and_then(|inlined| unwrap_identically_wrapped_equality(&inlined))
    }) else {
        return false;
    };
    // #19658: the wrapped operands may sit between the owner call and a later
    // assertion. `owner_call_reaches_read_unrewritten` reads them as reads
    // (a formatting-macro argument, `.as_slice()`, a literal index), so a
    // later pin that tells the versions apart keeps its own credit, and this
    // assertion is withheld wherever it sits in the test.
    // A module-qualified call (`other::make_bag(20)`) may name another
    // function than the same-named helper that runs the owner; ripr cannot
    // show which, so the plain verdict stands.
    if has_module_qualified_call(&text) {
        return false;
    }
    // #19658: a same-file helper's assertion (`check(&c)` with
    // `fn check(b: &Bag) { assert_eq!(format!("{:?}", b.items), ..) }`) names
    // the helper's parameter, which no owner call in the test binds, so the
    // checks below cannot see that the operand is the receiver the test ran
    // the owner on. Only a field compared against literals stays credited.
    // #20007: a helper parameter (`want`) whose every call in the test passes
    // literals (`check(&c, &[21])`) counts as literals there.
    if assertion_outside_test(test, assertion)
        && field_compared_against_non_literal(&text, path, &|operand| {
            helper_literal_argument::helper_parameter_bound_to_literals(
                operand,
                &assertion.text,
                test.body.as_str(),
                callee_bodies,
            )
        })
    {
        return true;
    }
    let reads = assertion_field_collection_reads(&text, path, mode.count_reads, mode.append_write);
    // #20020: a wrapped field read against literals alone is credited only
    // when the read's receiver is the binding the test ran the owner on.
    // A receiver built another way (`let other = Bag { items: vec![20] };`)
    // passes on both versions, as does a helper parameter the test fed
    // with such a receiver (`check(&other)`).
    if wrapped_literal_field_read_unbound(
        path,
        &reads,
        owner,
        test,
        assertion,
        &text,
        getter_reads_field,
        callee_bodies,
    ) {
        return true;
    }
    let unwrapped = OracleFact {
        text,
        ..assertion.clone()
    };
    field_collection_compared_side_owner_dependent(
        path,
        &reads,
        owner,
        test,
        &unwrapped,
        getter_reads_field,
        callee_bodies,
    )
}

/// Whether `assertion` is a same-file helper's assertion credited to the
/// test (`facts::test_helpers`): it sits outside the test's own lines and its
/// text is not in the test body. A macro-generated test is pinned to its
/// invocation line, so its lines say nothing here.
fn assertion_outside_test(test: &TestSummary, assertion: &OracleFact) -> bool {
    test.generated.is_none()
        && !(test.start_line..=test.end_line).contains(&assertion.line)
        && !test.body.as_str().contains(assertion.text.trim())
}

/// Whether one operand of the equality `text` reads the field collection
/// `path` and the other is not built from literals alone (`vec![21]`, `21`)
/// nor a helper parameter that `bound_to_literals` reads as literals.
fn field_compared_against_non_literal(
    text: &str,
    path: &str,
    bound_to_literals: &dyn Fn(&str) -> bool,
) -> bool {
    let Some([left, right]) = assertion_comparison_operands(text) else {
        return false;
    };
    let reads_field = |side: &str| {
        super::propagation_witness::whole_collection_read(side, path).is_some()
            || super::propagation_witness::subject_field_collection_read(side, path).is_some()
    };
    let literal = |side: &str| literal_only_operand(side) || bound_to_literals(side);
    (reads_field(left) && !literal(right)) || (reads_field(right) && !literal(left))
}

/// #20020: whether an unwrapped equality holds a field read against
/// literals alone whose receiver ripr cannot bind to an owner call in the
/// test, directly or through the same-file helper holding the assertion.
#[allow(
    clippy::too_many_arguments,
    reason = "the unwrapped comparison groups the write identity (path, reads) with the test, assertion and resolver callbacks it judges"
)]
fn wrapped_literal_field_read_unbound(
    path: &str,
    reads: &[FieldCollectionRead],
    owner: OwnerCall<'_>,
    test: &TestSummary,
    assertion: &OracleFact,
    text: &str,
    getter_reads_field: &dyn Fn(&str, &str, &str) -> bool,
    callee_bodies: &dyn Fn(&str) -> Vec<String>,
) -> bool {
    let Some(operands) = assertion_comparison_operands(text) else {
        return false;
    };
    reads.iter().any(|read| {
        let Some(side) = operands.iter().position(|side| {
            super::propagation_witness::subject_field_collection_read(side, path)
                .is_some_and(|found| found.binding == read.binding && found.getter == read.getter)
        }) else {
            return false;
        };
        if !literal_only_operand(operands[1 - side]) {
            return false;
        }
        let bound = if assertion_outside_test(test, assertion) {
            helper_parameter_owner_bound(path, read, owner, test, assertion, callee_bodies)
        } else {
            Some(
                owner_call_reaches_read_unrewritten(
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
                }),
            )
        };
        bound == Some(false)
    })
}

/// #20020: whether the helper parameter `read` names resolves, through the
/// test's calls of the one helper holding `assertion`, to a receiver the
/// test ran the owner on. `None` when no such helper can be identified, so
/// the plain verdict stands; a resolved helper whose parameter is rebound
/// or fed only with other receivers gives `Some(false)`.
fn helper_parameter_owner_bound(
    path: &str,
    read: &FieldCollectionRead,
    owner: OwnerCall<'_>,
    test: &TestSummary,
    assertion: &OracleFact,
    callee_bodies: &dyn Fn(&str) -> Vec<String>,
) -> Option<bool> {
    let masked = mask_comments_and_strings(&test.body);
    let mut names: Vec<String> = Vec::new();
    for (at, _) in masked.match_indices('(') {
        let head = masked[..at].trim_end().trim_end_matches('!');
        let start = head
            .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .map_or(0, |index| index + 1);
        let name = &head[start..];
        if !name.is_empty()
            && head[..start].chars().next_back().is_none_or(|ch| ch != '.')
            && !names.iter().any(|known| known == name)
        {
            names.push(name.to_owned());
        }
    }
    for name in names {
        let bodies = callee_bodies(&name);
        let [body] = bodies.as_slice() else {
            continue;
        };
        if !body.contains(assertion.text.trim()) {
            continue;
        }
        let masked_body = mask_comments_and_strings(body);
        let Some(signature_at) = masked_body.find(&format!("fn {name}")) else {
            continue;
        };
        let Some(open) = masked_body[signature_at..]
            .find('(')
            .map(|at| signature_at + at)
        else {
            continue;
        };
        let Some(close) = matching_parenthesis(&masked_body, open) else {
            continue;
        };
        let Some(parameters) = split_top_level_arguments(&masked_body[open + 1..close]) else {
            continue;
        };
        let Some(position) = parameters.iter().position(|parameter| {
            parameter.split(':').next().is_some_and(|head| {
                head.split_whitespace().next_back() == Some(read.binding.as_str())
            })
        }) else {
            continue;
        };
        let tail = &masked_body[close + 1..];
        let rebound = word_uses(tail, &read.binding).iter().any(|&at| {
            let before = tail[..at].trim_end();
            let after = tail[at + read.binding.len()..].trim_start();
            before
                .strip_suffix("let")
                .is_some_and(|head| head.is_empty() || head.ends_with([' ', '\t', ';', '{', '}']))
                || before.ends_with("let mut")
                || (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
        });
        if rebound {
            return Some(false);
        }
        let calls = free_call_argument_lists(&test.body, &name);
        if calls.is_empty() {
            return Some(false);
        }
        let masked = mask_comments_and_strings(&test.body);
        return Some(calls.iter().any(|(at, arguments)| {
            arguments.get(position).is_some_and(|argument| {
                call_argument_binding(argument).is_some_and(|binding| {
                    let call = format!("{binding}.{}(", owner.name());
                    let line = test.start_line + masked[..*at].matches('\n').count();
                    owner_calls_before_read(
                        &test.body,
                        test.start_line,
                        binding,
                        owner.name(),
                        line,
                        owner.impl_type(),
                    )
                    .into_iter()
                    .any(|call_at| {
                        let statement_start = masked[..call_at]
                            .rfind([';', '{', '}'])
                            .map_or(0, |index| index + 1);
                        masked[statement_start..call_at].trim().is_empty()
                            && bare_call_end(&masked, call_at, call.len()).is_some_and(|end| {
                                only_field_reads_between(&masked, end, *at, binding, None, path)
                            })
                    })
                })
            })
        }));
    }
    None
}

/// The bare binding a call argument names (`&c`, `&mut *c`), if it is one.
fn call_argument_binding(argument: &str) -> Option<&str> {
    let mut rest = argument.trim();
    loop {
        let stripped = rest
            .strip_prefix('&')
            .or_else(|| rest.strip_prefix('*'))
            .or_else(|| rest.strip_prefix('('))
            .map(str::trim_start)
            .or_else(|| rest.strip_prefix("mut ").map(str::trim_start));
        match stripped {
            Some(next) => rest = next,
            None => break,
        }
    }
    let end = rest
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(rest.len());
    let binding = &rest[..end];
    (end == rest.trim_end().len() && whole_binding_operand(binding)).then_some(binding)
}

/// Every argument list of a free call `name(..)` in `body`, with the
/// call's byte offset in `body`.
fn free_call_argument_lists(body: &str, name: &str) -> Vec<(usize, Vec<String>)> {
    let masked = mask_comments_and_strings(body);
    word_uses(&masked, name)
        .into_iter()
        .filter_map(|at| {
            let rest = masked[at + name.len()..].trim_start();
            if !rest.starts_with('(') {
                return None;
            }
            let open = at + name.len() + (masked[at + name.len()..].len() - rest.len());
            let close = matching_parenthesis(&masked, open)?;
            split_top_level_arguments(&masked[open + 1..close])
                .map(|args| (at, args.iter().map(|arg| (*arg).to_owned()).collect()))
        })
        .collect()
}

/// Whether `operand` holds only literals: numbers, strings, `true`/`false`
/// and `vec!` around them. Any other name may be a call or local that ran
/// the owner.
fn literal_only_operand(operand: &str) -> bool {
    let masked = mask_comments_and_strings(operand);
    let mut rest = masked.as_str();
    while let Some(start) = rest.find(|ch: char| ch.is_alphanumeric() || ch == '_') {
        let word_len = rest[start..]
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .unwrap_or(rest.len() - start);
        let word = &rest[start..start + word_len];
        let after = &rest[start + word_len..];
        let literal = word.starts_with(|ch: char| ch.is_ascii_digit())
            || matches!(word, "true" | "false")
            || (word == "vec" && after.starts_with('!'));
        if !literal {
            return false;
        }
        rest = after;
    }
    true
}

/// Whether `text` calls a function through a lowercase module path
/// (`other::make_bag(..)`, `crate::util::build(..)`), outside strings.
fn has_module_qualified_call(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    masked.match_indices("::").any(|(at, _)| {
        let before = &masked[..at];
        let qualifier_start = before
            .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .map_or(0, |index| index + 1);
        let after = &masked[at + 2..];
        let name_len = after
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .unwrap_or(after.len());
        before[qualifier_start..]
            .chars()
            .next()
            .is_some_and(char::is_lowercase)
            && name_len > 0
            && after[name_len..].trim_start().starts_with('(')
    })
}

/// The value-preserving forms `unwrap_identically_wrapped_equality` reads off
/// a compared operand. The same pure function applied to two operands that are
/// equal (or move together) leaves them equal (or moving together), so a
/// comparison wrapped alike on both sides has the verdict of the unwrapped one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OperandWrapper<'a> {
    /// `format!("{:?}", X)` or `format!("{}", X)`: the format string.
    Format(&'a str),
    /// `X.as_slice()`.
    AsSlice,
    /// `X.len()` (#19658). Lossy, but the same pure reader of two operands
    /// that move together leaves them moving together, and only a refusal
    /// reads this form.
    Len,
    /// `X.iter().collect::<Vec<_>>()` (#19658).
    IterCollect,
    /// `X[N]` with an integer literal `N`, the same on both sides (#19658).
    Index(&'a str),
}

/// How many identical wrappers `unwrap_identically_wrapped_equality` removes
/// (`format!("{:?}", format!("{:?}", format!("{:?}", c.items)))`, #19658).
const MAX_WRAPPER_DEPTH: usize = 8;

fn unwrap_operand(operand: &str) -> Option<(OperandWrapper<'_>, &str)> {
    let operand = operand.trim();
    for (suffix, wrapper) in [
        (".as_slice()", OperandWrapper::AsSlice),
        (".len()", OperandWrapper::Len),
        (".iter().collect::<Vec<_>>()", OperandWrapper::IterCollect),
    ] {
        if let Some(inner) = operand.strip_suffix(suffix)
            && !inner.trim().is_empty()
        {
            return Some((wrapper, inner.trim()));
        }
    }
    if let Some(indexed) = operand.strip_suffix(']')
        && let Some(open) = indexed.rfind('[')
        && let (inner, index) = (indexed[..open].trim(), &indexed[open + 1..])
        && !index.is_empty()
        && index.bytes().all(|byte| byte.is_ascii_digit())
        && !inner.is_empty()
        && !inner.ends_with('!')
    {
        return Some((OperandWrapper::Index(index), inner));
    }
    let args = operand.strip_prefix("format!(")?.strip_suffix(')')?;
    let [format, value] = split_top_level_arguments(args)?[..] else {
        return None;
    };
    matches!(format, "\"{:?}\"" | "\"{:#?}\"" | "\"{}\"")
        .then_some((OperandWrapper::Format(format), value))
}

/// `assert_eq!(left, right)` with the one wrapper both operands carry removed
/// (repeatedly, up to [`MAX_WRAPPER_DEPTH`]), or `None` when the assertion is not a plain
/// `assert_eq!` whose operands carry the same wrapper.
fn unwrap_identically_wrapped_equality(text: &str) -> Option<String> {
    if !text.trim_start().starts_with("assert_eq!") {
        return None;
    }
    let [mut left, mut right] = assertion_comparison_operands(text)?;
    let mut unwrapped = false;
    for _ in 0..MAX_WRAPPER_DEPTH {
        let (Some((left_wrapper, left_inner)), Some((right_wrapper, right_inner))) =
            (unwrap_operand(left), unwrap_operand(right))
        else {
            break;
        };
        if left_wrapper != right_wrapper {
            break;
        }
        (left, right, unwrapped) = (left_inner, right_inner, true);
    }
    unwrapped.then(|| format!("assert_eq!({left}, {right})"))
}

/// A plain local name (`c`), the shape a whole-receiver comparison reads.
fn whole_binding_operand(side: &str) -> bool {
    side.chars()
        .next()
        .is_some_and(|ch| ch.is_lowercase() || ch == '_')
        && side.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
        && side != "_"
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
    callee_bodies: &dyn Fn(&str) -> Vec<String>,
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
    if field_collection_compared_side_owner_dependent(
        path,
        &reads,
        owner,
        test,
        assertion,
        getter_reads_field,
        callee_bodies,
    ) || field_collection_wrapped_side_owner_dependent(
        path,
        FieldReadMode {
            count_reads,
            append_write,
        },
        owner,
        test,
        assertion,
        getter_reads_field,
        callee_bodies,
    ) {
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
    erasable: ErasableSetup<'_>,
) -> bool {
    let masked = mask_comments_and_strings(&test.body);
    let offset = read_window_end(&masked, test.start_line, read_line);
    let (Some(before_masked), Some(before)) = (masked.get(..offset), test.body.get(..offset))
    else {
        return true;
    };
    let mut statements = Vec::new();
    let mut start = 0;
    // Brace depth where each statement begins, so a rewrite inside an `if`,
    // loop or closure body is told apart from one in the declaring block.
    let mut depth = 0usize;
    let mut start_depth = 0usize;
    for (at, ch) in before_masked.char_indices() {
        if matches!(ch, ';' | '{' | '}') {
            statements.push((start, at, start_depth));
            start = at + 1;
            match ch {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            start_depth = depth;
        }
    }
    statements.push((start, before_masked.len(), start_depth));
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
    // #19220: each side's history both as written (every statement that
    // drives it) and restarted at its last erasing rewrite of the compared
    // field. The pair is refused when either reading matches, so a restart
    // only ever withholds: a rewrite honoured on one side but not the other
    // (one guarded by an `if`) cannot turn matching histories into
    // differing ones.
    let mut full_histories: Vec<Vec<String>> = Vec::new();
    let mut histories: Vec<Vec<String>> = Vec::new();
    for (binding, getter) in bindings {
        let mut full_history = Vec::new();
        let mut history = Vec::new();
        // #19220: per history entry, whether a later `clear()` or field
        // assignment provably erases everything it did (it touched only the
        // compared field). An entry that may have set other owner state keeps
        // the history from restarting past it.
        let mut erased_by_field_rewrite: Vec<bool> = Vec::new();
        let mut constructed = false;
        // #19220: where the live declaration sits (history index, brace depth,
        // whether it builds an empty collection), so an unconditional full
        // rewrite of the compared field can drop the history it erases.
        let mut declaration: Option<(usize, usize, bool)> = None;
        // Block conditions (`if f1 {`) are deliberately not part of the
        // history: two conditions cannot be shown to diverge from their text
        // (`if ready` against `if ready == true`), so a pair that matches
        // except for its guards stays refused.
        for &(from, to, stmt_depth) in &statements {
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
            let driven = || {
                (mentions(code, binding) && {
                    let stripped = strip_sibling_field_reads(code, binding, path);
                    !only_field_reads_between(&stripped, 0, stripped.len(), binding, *getter, path)
                })
                .then(|| abstracted(text, binding))
            };
            let mut entry = None;
            let full_entry;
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
                declaration = Some((
                    history.len(),
                    stmt_depth,
                    empty_constructor(rhs) && erasable.constructor_starts_empty(rhs, path),
                ));
                entry = Some(format!("let {}", abstracted(rhs, binding)));
                full_entry = entry.clone();
            } else if let Some((index, decl_depth, empty)) = declaration
                && stmt_depth == decl_depth
                && let Some(rewrite) = full_rewrite(code, text, binding, path)
                && !mentions(rewrite.rhs, binding)
                && !bindings
                    .keys()
                    .any(|other| other != binding && mentions(rewrite.rhs, other))
                && (rewrite.kind != RewriteKind::Clear || empty)
                && (rewrite.kind == RewriteKind::Owner
                    || erased_by_field_rewrite
                        .get(index + 1..)
                        .is_some_and(|erased| erased.iter().all(|&only_field| only_field)))
            {
                // Everything before an unconditional full rewrite of the
                // compared field is erased, so the history restarts there.
                full_entry = driven();
                match rewrite.kind {
                    RewriteKind::Clear => history.truncate(index + 1),
                    RewriteKind::Field => {
                        history.truncate(index + 1);
                        entry = Some(abstracted(text, binding));
                    }
                    RewriteKind::Owner => {
                        history.truncate(index);
                        declaration = Some((
                            index,
                            decl_depth,
                            empty_constructor(rewrite.rhs)
                                && erasable.constructor_starts_empty(rewrite.rhs, path),
                        ));
                        entry = Some(format!("let {}", abstracted(rewrite.rhs, binding)));
                    }
                }
            } else {
                entry = driven();
                full_entry = entry.clone();
            }
            full_history.extend(full_entry);
            erased_by_field_rewrite.truncate(history.len());
            if let Some(entry) = entry {
                history.push(entry);
                erased_by_field_rewrite.push(erasable.touches_only_field(code, binding, path));
            }
        }
        if !constructed {
            return true;
        }
        full_histories.push(full_history);
        histories.push(history);
    }
    full_histories.windows(2).all(|pair| pair[0] == pair[1])
        || histories.windows(2).all(|pair| pair[0] == pair[1])
}

/// #19220: what the twin history needs to know before a `clear()` or field
/// assignment may erase earlier statements: the owner's name and the bodies of
/// workspace functions by name.
#[derive(Clone, Copy)]
struct ErasableSetup<'a> {
    owner: &'a str,
    callee_bodies: &'a dyn Fn(&str) -> Vec<String>,
}

impl ErasableSetup<'_> {
    /// Whether `statement` changes nothing of `binding` but its `path` field,
    /// so emptying or reassigning that field erases all it did: a statement
    /// that names `binding` only as `binding.path…`, or a bare owner call
    /// `binding.owner(..)` naming `binding` once whose every body reads and
    /// writes no `self` state but `self.path`. Anything else (another method,
    /// an owner that may set a counter or a scale, an unknown body) is not
    /// provably erased.
    fn touches_only_field(&self, statement: &str, binding: &str, path: &str) -> bool {
        let uses = word_uses(statement, binding);
        if uses.is_empty() {
            return false;
        }
        let field = format!("{binding}.{path}");
        let only_field = uses.iter().all(|&at| {
            statement[at..]
                .strip_prefix(&field)
                .is_some_and(|rest| !rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_'))
        });
        if only_field {
            return true;
        }
        let trimmed = statement.trim();
        let call = format!("{binding}.{}(", self.owner);
        if uses.len() != 1 || !trimmed.starts_with(&call) {
            return false;
        }
        // The owner call must be the whole statement: a chained call after
        // it (`d.add(20).set_scale(2)`) runs another method on the owner.
        let mut depth = 0usize;
        let mut close = None;
        let open = call.len() - 1;
        for (at, ch) in trimmed[open..]
            .char_indices()
            .map(|(at, ch)| (open + at, ch))
        {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        if close.is_none_or(|close| !trimmed[close + 1..].trim().is_empty()) {
            return false;
        }
        let bodies = (self.callee_bodies)(self.owner);
        !bodies.is_empty() && bodies.iter().all(|body| self_touches_only(body, path))
    }

    /// Whether the constructor `rhs` (`Bag::new()`) provably leaves `path`
    /// empty: every workspace body of that associated function is a single
    /// struct literal of the type (`Self { items: Vec::new(), .. }`, no
    /// statements before it) that sets the field to an empty std sequence
    /// (`Vec::new()`, `Vec::default()`, `vec![]`, `VecDeque::new()`). A body
    /// that cannot be found (a derived `Default`), delegates, seeds the field
    /// or pushes after building it is not proof.
    ///
    /// `builder_override::constructor_starts_empty` is the AST owner of the
    /// same question for map and set fields; its collection list feeds the
    /// keyed-read credit, so it is not widened to sequences here.
    fn constructor_starts_empty(&self, rhs: &str, path: &str) -> bool {
        // `Bag::new` selects that type's associated function.
        let Some(name) = rhs.trim().strip_suffix("()") else {
            return false;
        };
        let Some((type_path, _)) = name.rsplit_once("::") else {
            return false;
        };
        let type_name = type_path.rsplit("::").next().unwrap_or(type_path);
        let bodies = (self.callee_bodies)(name);
        !bodies.is_empty()
            && bodies.iter().all(|body| {
                let masked = mask_comments_and_strings(body);
                // Drop a carried signature and the closing brace.
                let inner = match masked.find('{') {
                    Some(brace) if masked[..brace].contains("fn ") => masked
                        .get(brace + 1..)
                        .and_then(|rest| rest.trim_end().strip_suffix('}'))
                        .unwrap_or_default(),
                    _ => masked.as_str(),
                };
                let inner = inner.trim();
                let literal = ["Self", type_name].iter().any(|head| {
                    inner
                        .strip_prefix(head)
                        .is_some_and(|rest| rest.trim_start().starts_with('{'))
                });
                // Brace depth before each byte: the literal's own braces must
                // close at the body's last byte (no `.seeded()` after it), and
                // the field must be named at its top level (not in a nested
                // literal).
                let mut depth_at = Vec::with_capacity(inner.len());
                let mut depth = 0usize;
                let mut closed_at = None;
                for (at, byte) in inner.bytes().enumerate() {
                    depth_at.push(depth);
                    match byte {
                        b'{' | b'(' | b'[' => depth += 1,
                        b'}' | b')' | b']' => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 && closed_at.is_none() {
                                closed_at = Some(at);
                            }
                        }
                        _ => {}
                    }
                }
                let whole_body = closed_at.is_some_and(|at| at + 1 == inner.len());
                let uses = word_uses(inner, path);
                literal
                    && whole_body
                    && !inner.contains(';')
                    && uses.len() == 1
                    && uses.iter().all(|&at| depth_at.get(at) == Some(&1))
                    && uses.iter().all(|&at| {
                        let rest = inner[at + path.len()..].trim_start();
                        rest.strip_prefix(':').is_some_and(|value| {
                            let value: String = value
                                .split([',', '}'])
                                .next()
                                .unwrap_or_default()
                                .chars()
                                .filter(|ch| !ch.is_whitespace())
                                .collect();
                            matches!(
                                value.as_str(),
                                "vec![]"
                                    | "Vec::new()"
                                    | "Vec::default()"
                                    | "VecDeque::new()"
                                    | "VecDeque::default()"
                            )
                        })
                    })
            })
    }
}

/// Byte offsets of `name` as a whole word, not after `.` (not a field or
/// method of something else).
fn word_uses(text: &str, name: &str) -> Vec<usize> {
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    text.match_indices(name)
        .filter(|(at, found)| {
            !text[..*at]
                .chars()
                .next_back()
                .is_some_and(|ch| ident(ch) || ch == '.')
                && !text[at + found.len()..].starts_with(ident)
        })
        .map(|(at, _)| at)
        .collect()
}

/// Whether every `self` in a method body is `self.path` (`self.items.push(x)`),
/// so running it changes no owner state but that field.
fn self_touches_only(body: &str, path: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    let field = format!("self.{path}");
    // A body that carries its signature names `&mut self` before the first
    // brace; only the statements after it run.
    let start = masked
        .find('{')
        .filter(|&brace| masked[..brace].contains("fn "))
        .map_or(0, |brace| brace + 1);
    word_uses(&masked, "self")
        .iter()
        .filter(|&&at| at >= start)
        .all(|&at| {
            // A bare `self` returned for chaining (`self` as the tail, or
            // `return self;`) hands the owner back without changing it.
            let after = masked[at + "self".len()..].trim_start();
            let before = masked[..at].trim_end();
            let returned = (after.is_empty() || after.starts_with([';', '}']))
                && (before.ends_with([';', '{', '}'])
                    || before
                        .strip_suffix("return")
                        .is_some_and(|head| head.trim_end().ends_with([';', '{', '}'])));
            let field_only = masked[at..].strip_prefix(&field).is_some_and(|rest| {
                !rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_')
            });
            returned || field_only
        })
}

/// How a statement rewrites the compared field.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RewriteKind {
    /// `b.items.clear()`: the field is emptied.
    Clear,
    /// `b.items = rhs`.
    Field,
    /// `b = rhs` / `*b = rhs`: the whole owner is replaced.
    Owner,
}

struct FullRewrite<'a> {
    kind: RewriteKind,
    rhs: &'a str,
}

/// #19220: `rhs` builds an empty value without arguments (`Bag::new()`,
/// `Vec::default()`), so a later `clear()` returns the field to that state.
fn empty_constructor(rhs: &str) -> bool {
    let rhs = rhs.trim();
    ["::new()", "::default()"].iter().any(|tail| {
        rhs.strip_suffix(tail).is_some_and(|head| {
            !head.is_empty()
                && head
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | ':' | '<' | '>'))
        })
    })
}

/// #19220: whether the statement fully rewrites `binding`'s compared field
/// (`path`): `b.path.clear()`, `b.path = rhs`, `b = rhs` or `*b = rhs`. A
/// compound assignment, a comparison or anything else is not a full rewrite.
fn full_rewrite<'a>(
    code: &str,
    text: &'a str,
    binding: &str,
    path: &str,
) -> Option<FullRewrite<'a>> {
    let trimmed = code.trim();
    if trimmed == format!("{binding}.{path}.clear()") {
        return Some(FullRewrite {
            kind: RewriteKind::Clear,
            rhs: "",
        });
    }
    let (lhs, rhs) = text.split_once('=')?;
    if rhs.starts_with(['=', '>'])
        || lhs.ends_with(['=', '!', '<', '>', '+', '-', '*', '/', '%', '&', '|', '^'])
    {
        return None;
    }
    let lhs = lhs.trim();
    let kind = if lhs == format!("{binding}.{path}") {
        RewriteKind::Field
    } else if lhs == binding
        || lhs
            .strip_prefix('*')
            .is_some_and(|rest| rest.trim() == binding)
    {
        RewriteKind::Owner
    } else {
        return None;
    };
    Some(FullRewrite { kind, rhs })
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

/// #18003: how ripr judges whether a compared side is independent of the owner.
struct TwinIndependence<'a> {
    test: &'a TestSummary,
    /// Full assertion text (`assert_eq!(..);`) for operand call-site lookup.
    assertion_text: &'a str,
    owner: &'a str,
    /// The compared field path (`items` in `d.items`).
    path: &'a str,
    read_line: usize,
    /// Every same-crate function body with the given name (free or associated).
    callee_bodies: &'a dyn Fn(&str) -> Vec<String>,
    owner_fed: &'a std::collections::BTreeMap<&'a str, Option<&'a str>>,
    /// Memoized `callee_bodies` lookups by name.
    body_cache: std::cell::RefCell<std::collections::BTreeMap<String, std::rc::Rc<Vec<String>>>>,
    /// Bindings whose independence is being judged further up the stack.
    visiting: std::cell::RefCell<Vec<String>>,
}

/// Std types whose associated functions (`Vec::new`) are never a crate body.
fn twin_std_type(word: &str) -> bool {
    matches!(
        word,
        "Vec"
            | "String"
            | "HashMap"
            | "HashSet"
            | "BTreeMap"
            | "BTreeSet"
            | "VecDeque"
            | "Box"
            | "Rc"
            | "Arc"
            | "Option"
            | "Result"
    )
}

/// The type a call's path names (`Bag` in `Bag::new(`, also through a
/// turbofish `Vec::<u32>::new(`) when the identifier at `from` is
/// path-qualified by a capitalized segment; module qualifiers and method
/// receivers give `None` and resolve by name.
fn twin_path_qualifier(text: &str, from: usize) -> Option<&str> {
    let mut head = text[..from].trim_end().strip_suffix("::")?.trim_end();
    if head.ends_with('>') {
        let mut depth = 0usize;
        let mut cut = None;
        for (pos, ch) in head.char_indices().rev() {
            match ch {
                '>' => depth += 1,
                '<' if depth == 1 => {
                    cut = Some(pos);
                    break;
                }
                '<' => depth -= 1,
                _ => {}
            }
        }
        head = head[..cut?]
            .trim_end()
            .strip_suffix("::")
            .unwrap_or(&head[..cut?]);
    }
    let start = head
        .char_indices()
        .rev()
        .take_while(|&(_, c)| twin_ident(c))
        .last()
        .map_or(head.len(), |(pos, _)| pos);
    let segment = &head[start..];
    segment
        .chars()
        .next()
        .is_some_and(char::is_uppercase)
        .then_some(segment)
}

/// Names with no declaration in the crate that are known not to run the
/// owner: std constructors, conversions and collection mutators. Any other
/// name without a resolvable body is unresolved.
fn twin_std_name(word: &str) -> bool {
    matches!(
        word,
        "new"
            | "default"
            | "from"
            | "with_capacity"
            | "from_iter"
            | "Some"
            | "Ok"
            | "Err"
            | "to_string"
            | "to_owned"
            | "into"
            | "to_vec"
            | "clone"
            | "push"
            | "push_str"
            | "insert"
            | "extend"
            | "collect"
            | "iter"
            | "into_iter"
            | "unwrap"
            | "len"
            | "expect"
            | "unwrap_or"
            | "unwrap_or_default"
            | "cloned"
            | "copied"
            | "rev"
            | "as_slice"
            | "as_ref"
            | "parse"
            | "try_into"
            | "clear"
            | "truncate"
            | "pop"
            | "sort"
            | "dedup"
            | "reverse"
    )
}

/// #18003: whether `text` (from the twin's declaration; the field rewrite at
/// `rewrite_at`) carries a value derived from `binding` before the rewrite
/// into a statement after it that touches `binding`. Every identifier in a
/// statement that mentions `binding` before the rewrite, or that mentions an
/// already derived name anywhere, is derived (an over-approximation that only
/// withholds credit).
fn twin_snapshot_restored(text: &str, rewrite_at: usize, binding: &str) -> bool {
    let mut derived: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    let mut at = 0usize;
    let statements: Vec<(usize, &str)> = text
        .split(';')
        .map(|stmt| {
            // A statement starts at its first token, so the rewrite
            // statement itself (`d.items = e.items`) counts as after it.
            let start = at + (stmt.len() - stmt.trim_start().len());
            at += stmt.len() + 1;
            (start, stmt)
        })
        .collect();
    // Propagate to a fixed point: a later statement can feed an earlier
    // derived name only through a loop, which the text order cannot show,
    // so iterate until no new name appears.
    loop {
        let before = derived.len();
        for &(start, stmt) in &statements {
            let tokens: Vec<&str> = twin_tokens(stmt)
                .into_iter()
                .filter(|&(from, to)| {
                    let after = stmt[to..].trim_start();
                    !twin_path_step(stmt[..from].trim_end())
                        && !after.starts_with(['(', '!'])
                        && !after.starts_with("::")
                        && !matches!(
                            &stmt[from..to],
                            "let"
                                | "mut"
                                | "ref"
                                | "move"
                                | "if"
                                | "else"
                                | "match"
                                | "for"
                                | "in"
                                | "while"
                                | "loop"
                                | "return"
                                | "true"
                                | "false"
                                | "as"
                                | "self"
                                | "std"
                                | "core"
                                | "alloc"
                                | "crate"
                                | "super"
                        )
                })
                .map(|(from, to)| &stmt[from..to])
                .collect();
            let touches_binding = tokens.contains(&binding);
            let pre_rewrite = start < rewrite_at;
            if (touches_binding && pre_rewrite) || tokens.iter().any(|t| derived.contains(t)) {
                for token in tokens {
                    if token != binding && !token.starts_with(|ch: char| ch.is_ascii_digit()) {
                        derived.insert(token);
                    }
                }
            }
        }
        if derived.len() == before {
            break;
        }
    }
    statements.iter().any(|&(start, stmt)| {
        start >= rewrite_at && {
            let tokens: Vec<&str> = twin_tokens(stmt)
                .into_iter()
                .map(|(from, to)| &stmt[from..to])
                .collect();
            tokens.contains(&binding) && tokens.iter().any(|t| derived.contains(t))
        }
    })
}

/// Std methods that dispatch to a crate trait impl under another name
/// (`collect` runs `FromIterator::from_iter`, `into` runs `From::from`).
/// A crate body under that name must also be owner-free.
fn twin_dispatched_names(word: &str) -> &'static [&'static str] {
    match word {
        "collect" => &["from_iter"],
        "into" => &["from"],
        "try_into" => &["try_from"],
        "parse" => &["from_str"],
        "to_string" => &["fmt"],
        "to_owned" | "cloned" | "to_vec" => &["clone"],
        "copied" => &["clone"],
        "unwrap_or_default" => &["default"],
        "sort" => &["cmp"],
        "dedup" => &["eq"],
        _ => &[],
    }
}

/// Std macros whose expansion never runs a crate function by itself.
fn twin_std_macro(word: &str) -> bool {
    matches!(
        word,
        "vec"
            | "format"
            | "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "println"
            | "print"
            | "eprintln"
            | "eprint"
            | "write"
            | "writeln"
            | "matches"
            | "panic"
            | "unreachable"
            | "todo"
            | "unimplemented"
            | "concat"
            | "stringify"
    )
}

/// Whether the identifier `word` is called by the text `after` it: `(` or,
/// for a function or method name, a turbofish `::<..>(`.
fn twin_call_follows(word: &str, after: &str) -> bool {
    let after = after.trim_start();
    after.starts_with('(')
        || (after.starts_with("::<") && word.starts_with(|ch: char| ch.is_lowercase() || ch == '_'))
}

/// Whether a name is the callee of a parenthesized call: `(make_bag)(20)`
/// or `((make_bag))(20)` runs `make_bag` like `make_bag(20)` (#19677).
/// `before` is the text ahead of the name and `after` the text after it.
/// The opening parenthesis must group (not follow a callee, an index,
/// another group, a turbofish or a macro name), so the argument in
/// `apply(make_bag)(20)` is not read as the callee. A keyword (`return`,
/// `if`, `match`), `=>`, `->`, a spaced comparison or a prefix `!` still
/// groups.
fn twin_parenthesized_call(before: &str, after: &str) -> bool {
    let mut before = before.trim_end();
    let mut after = after.trim_start();
    let mut wrapped = false;
    while let (Some(open), Some(close)) = (before.strip_suffix('('), after.strip_prefix(')')) {
        let ahead = open.trim_end();
        if twin_paren_follows_callee(ahead, open.len() > ahead.len()) {
            return false;
        }
        before = ahead;
        after = close.trim_start();
        wrapped = true;
    }
    wrapped && after.starts_with('(')
}

/// `text` up to the first `;` outside brackets (`vec![20; n]` keeps its
/// repeat count).
fn twin_statement(text: &str) -> &str {
    let mut depth = 0i64;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ';' if depth <= 0 => return &text[..at],
            _ => {}
        }
    }
    text
}

/// A numeric literal with an optional fraction and type suffix (`20`,
/// `1_000u64`, `1.5f32`), and nothing else.
fn twin_numeric_literal(text: &str) -> bool {
    let (int, rest) = text.split_at(
        text.find(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
            .unwrap_or(text.len()),
    );
    if !int.starts_with(|ch: char| ch.is_ascii_digit()) {
        return false;
    }
    let suffix = match rest.strip_prefix('.') {
        Some(fraction) => {
            let digits = fraction
                .find(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
                .unwrap_or(fraction.len());
            if !fraction.starts_with(|ch: char| ch.is_ascii_digit()) {
                return false;
            }
            &fraction[digits..]
        }
        None => rest,
    };
    suffix.is_empty()
        || matches!(
            suffix,
            "u8" | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "f32"
                | "f64"
        )
}

/// Whether the identifier ending at `to` is a macro invocation (`name!`, not
/// `name != x`).
fn twin_macro_call(text: &str, to: usize) -> bool {
    let after = text[to..].trim_start();
    after.starts_with('!') && !after.starts_with("!=")
}

/// The operator-trait methods an expression's operators may dispatch to
/// (`d += x` runs `AddAssign::add_assign`, `b << x` runs `Shl::shl`). Over-
/// approximates: a reference `&` also asks for `bitand`, which only matters
/// when the crate declares such a body that reaches the owner.
fn twin_operator_methods(text: &str) -> Vec<&'static str> {
    const COMPOUND: [(&str, &str); 10] = [
        ("<<=", "shl_assign"),
        (">>=", "shr_assign"),
        ("+=", "add_assign"),
        ("-=", "sub_assign"),
        ("*=", "mul_assign"),
        ("/=", "div_assign"),
        ("%=", "rem_assign"),
        ("^=", "bitxor_assign"),
        ("&=", "bitand_assign"),
        ("|=", "bitor_assign"),
    ];
    const BINARY: [(&str, &[&str]); 11] = [
        ("<<", &["shl"]),
        (">>", &["shr"]),
        ("+", &["add"]),
        ("-", &["sub", "neg"]),
        ("*", &["mul", "deref", "deref_mut"]),
        ("/", &["div"]),
        ("%", &["rem"]),
        ("^", &["bitxor"]),
        ("&", &["bitand"]),
        ("|", &["bitor"]),
        ("[", &["index", "index_mut"]),
    ];
    let mut methods = Vec::new();
    for (op, method) in COMPOUND {
        if text.contains(op) {
            methods.push(method);
        }
    }
    for (op, names) in BINARY {
        if text.contains(op) {
            methods.extend_from_slice(names);
        }
    }
    if text.replace("!=", "").contains('!') {
        methods.push("not");
    }
    methods
}

/// A `.` or `::` path or field step before a token, but not a `..` range or
/// struct-update marker.
fn twin_path_step(before: &str) -> bool {
    (before.ends_with('.') && !before.ends_with("..")) || before.ends_with("::")
}

/// A keyword that may be followed by a parenthesized expression.
/// Whether an opening parenthesis after `ahead` (its text with trailing
/// space trimmed; `spaced` when space was trimmed) calls or indexes into
/// what `ahead` ends with rather than grouping.
fn twin_paren_follows_callee(ahead: &str, spaced: bool) -> bool {
    let mut back = ahead.chars().rev();
    match (back.next(), back.next()) {
        (Some(ch), _) if twin_ident(ch) => {
            let word_start = ahead
                .char_indices()
                .rev()
                .take_while(|(_, ch)| twin_ident(*ch))
                .last()
                .map_or(0, |(at, _)| at);
            !twin_keyword_before_paren(&ahead[word_start..])
        }
        (Some(')' | ']'), _) => true,
        // `f::<T>(..)` calls; `=>`, `->` and a spaced `a > (..)` group.
        (Some('>'), Some(prev)) => !(matches!(prev, '=' | '-') || spaced || prev.is_whitespace()),
        // `name!(..)` is a macro; a prefix `!(..)` negates a group.
        (Some('!'), Some(prev)) => twin_ident(prev),
        _ => false,
    }
}

fn twin_keyword_before_paren(word: &str) -> bool {
    matches!(
        word,
        "if" | "else"
            | "match"
            | "for"
            | "in"
            | "while"
            | "loop"
            | "return"
            | "as"
            | "move"
            | "let"
            | "ref"
            | "mut"
            | "unsafe"
            | "dyn"
            | "fn"
    )
}

fn twin_ident(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Identifier tokens of `text` with their byte ranges.
pub(super) fn twin_tokens(text: &str) -> Vec<(usize, usize)> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (at, ch) in text.char_indices() {
        match (twin_ident(ch), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                tokens.push((from, at));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        tokens.push((from, text.len()));
    }
    tokens
}

/// The start of each let pattern, independent of whitespace after the keyword.
pub(super) fn twin_let_patterns(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.match_indices("let").filter_map(move |(at, word)| {
        let before = &text[..at];
        let after = &text[at + word.len()..];
        (!before.chars().next_back().is_some_and(twin_ident)
            && !before.ends_with("r#")
            && !after.starts_with(twin_ident))
        .then(|| (at, after.trim_start()))
    })
}

fn twin_declares(text: &str, name: &str) -> bool {
    twin_let_patterns(text).any(|(_, rest)| {
        let pattern = rest.split(['=', ';']).next().unwrap_or_default();
        twin_tokens(pattern)
            .into_iter()
            .any(|(start, end)| &pattern[start..end] == name)
    })
}

impl TwinIndependence<'_> {
    /// Whole-field equality can hide the owner in a helper result or a local
    /// initialized from it. Keep literal-only comparisons (including slices)
    /// on the existing path; judge calls and their local arguments transitively.
    fn compared_operand_independent(&self, operand: &str) -> bool {
        let masked = mask_comments_and_strings(operand);
        let needs_resolution = twin_tokens(&masked).into_iter().any(|(from, to)| {
            let name = &masked[from..to];
            twin_call_follows(name, &masked[to..])
                || twin_parenthesized_call(&masked[..from], &masked[to..])
                || (twin_macro_call(&masked, to) && !twin_std_macro(name))
                || (!twin_path_step(masked[..from].trim_end()) && self.is_local(name))
        });
        let value = masked.trim();
        let value = value.strip_prefix('&').unwrap_or(value).trim();
        let rhs_base = self.compared_operand_base(operand);
        !needs_resolution || self.rhs_independent(value, 0, rhs_base.unwrap_or(0))
    }

    fn compared_operand_base(&self, operand: &str) -> Option<usize> {
        let side = operand
            .trim()
            .strip_prefix('&')
            .unwrap_or(operand.trim())
            .trim();
        let assertion = self.assertion_text.trim();
        let offset = assertion.find(side)?;
        let masked = mask_comments_and_strings(&self.test.body);
        let assert_at = masked.find(assertion)?;
        Some(assert_at + offset)
    }

    /// Whether `binding`, as declared and rewritten before the read, is built
    /// only from values ripr can show are independent of the owner. A pattern
    /// binding, a `&mut` escape to an unresolved call, an owner call on the
    /// binding, a helper whose body (one level deep) calls the owner and an
    /// ambiguous callee all fail closed.
    fn binding_independent(&self, binding: &str, depth: usize) -> bool {
        self.binding_independent_at(binding, depth, usize::MAX)
    }

    fn binding_independent_at(&self, binding: &str, depth: usize, before_use: usize) -> bool {
        if depth > 3 || self.owner_fed.contains_key(binding) {
            return false;
        }
        // A binding already being judged further up is decided by that
        // frame: its result is part of the same conjunction.
        if self.visiting.borrow().iter().any(|seen| seen == binding) {
            return true;
        }
        self.visiting.borrow_mut().push(binding.to_string());
        let independent = self.binding_independent_inner(binding, depth, before_use);
        self.visiting.borrow_mut().pop();
        independent
    }

    fn binding_independent_inner(&self, binding: &str, depth: usize, before_use: usize) -> bool {
        let masked = mask_comments_and_strings(&self.test.body);
        let end = read_window_end(&masked, self.test.start_line, self.read_line).min(before_use);
        let window = masked.get(..end).unwrap_or_default();
        // (position, right-hand side; None = unresolved)
        let mut events: Vec<(usize, Option<String>)> = Vec::new();
        // `let` followed by any whitespace (`let\n d = ..`) starts a pattern.
        for (at, rest) in twin_let_patterns(window) {
            let pattern = rest.split(['=', ';']).next().unwrap_or_default();
            let simple = rest
                .strip_prefix("mut")
                .filter(|after| after.starts_with(char::is_whitespace))
                .map_or(rest, str::trim_start);
            if let Some(after) = simple.strip_prefix(binding)
                && !after.starts_with(twin_ident)
            {
                let stmt = twin_statement(after);
                events.push((at, stmt.split_once('=').map(|(_, rhs)| rhs.to_string())));
            } else if twin_tokens(pattern)
                .iter()
                .any(|&(from, to)| &pattern[from..to] == binding)
            {
                events.push((at, None));
            }
        }
        // A plain reassignment `binding = rhs;`. An assignment anywhere else
        // (a match arm `k => d = make_bag(20),`, a closure body
        // `|| d = make_bag(20)`) cannot be traced, so it is unresolved.
        for (from, to) in twin_tokens(window) {
            if &window[from..to] != binding {
                continue;
            }
            let before = window[..from].trim_end();
            let after = window[to..].trim_start();
            // `let d = ..` and `let mut d = ..` are read by the `let` scan.
            let keyword = before
                .rsplit(|ch: char| !twin_ident(ch))
                .next()
                .unwrap_or_default();
            if twin_path_step(before) || matches!(keyword, "let" | "mut") {
                continue;
            }
            let at_statement = before.is_empty() || before.ends_with([';', '{', '}']);
            if let Some(rhs) = after.strip_prefix('=')
                && !rhs.starts_with(['=', '>'])
            {
                events.push((from, at_statement.then(|| twin_statement(rhs).to_string())));
            }
        }
        // A definition inside a nested block (`if flag() { d = Bag::new(); }`,
        // an inner-block shadow, a loop body) may not run or may not reach
        // the read, so the textually last one is not necessarily live. Mixed
        // depths leave the live definition unresolved: fail closed, as
        // `field_rewrite` ignores a nested rewrite.
        let block_depth = |at: usize| {
            window[..at].chars().fold(0i64, |depth, ch| match ch {
                '{' => depth + 1,
                '}' => depth - 1,
                _ => depth,
            })
        };
        // An alias or argument (judged below the twin) with several
        // definitions may be read at an earlier one than the last (`let e =
        // make_bag(20); let d = e; let e = Bag::new();`): unresolved.
        if depth > 0 && events.len() > 1 {
            return false;
        }
        let mut depths = events.iter().map(|(at, _)| block_depth(*at));
        if let Some(first) = depths.next()
            && depths.any(|other| other != first)
        {
            return false;
        }
        let Some((live_at, rhs)) = events.into_iter().max_by_key(|(at, _)| *at) else {
            // No declaration in the test (a parameter, a loop variable).
            return true;
        };
        let Some(rhs) = rhs else {
            return false;
        };
        // A later top-level `d.items.clear()` or `d.items = rhs` replaces the
        // whole compared field, so only what follows it (and that `rhs`)
        // decides: `d.add(20); d.items.clear(); d.items.push(20)` is
        // independent of the owner.
        let (live_at, rhs) = match (depth == 0)
            .then(|| self.field_rewrite(window, live_at, binding))
            .flatten()
        {
            Some((at, field_rhs)) => {
                // A value taken from the twin before the rewrite
                // (`let snap = d.items.clone(); d.items.clear();
                // d.items.extend(snap)`) may carry the owner's effect back.
                if twin_snapshot_restored(&window[live_at..], at - live_at, binding) {
                    return false;
                }
                (at, field_rhs.unwrap_or_else(|| "Vec::new()".to_string()))
            }
            None => (live_at, rhs),
        };
        let after_decl = &window[live_at..];
        let owner_call = format!("{binding}.{}(", self.owner);
        if after_decl.replace(' ', "").contains(&owner_call) {
            return false;
        }
        // Any later statement that mentions the binding together with the
        // owner (a function pointer, a path call) or with an owner-fed
        // binding (a swap, a replace, an extend, an assignment) may carry the
        // owner's effect into it.
        let mentions =
            |stmt: &str, word: &str| twin_tokens(stmt).iter().any(|&(f, t)| &stmt[f..t] == word);
        if after_decl.split(';').any(|stmt| {
            mentions(stmt, binding)
                && (mentions(stmt, self.owner)
                    || self.owner_fed.keys().any(|fed| mentions(stmt, fed)))
        }) {
            return false;
        }
        if !self.escapes_independent(after_decl, binding) {
            return false;
        }
        // A method called in a statement that touches the binding may run the
        // owner (`d.extend(x)` with `fn extend(&mut self, x) { self.add(x) }`).
        // So may an operator overload (`d += x`, `d << x`) or a crate macro
        // (`fill!(d, x)`) whose expansion ripr cannot read.
        let method_free = after_decl.split(';').all(|stmt| {
            !mentions(stmt, binding)
                || (twin_tokens(stmt).into_iter().all(|(from, to)| {
                    let word = &stmt[from..to];
                    if twin_macro_call(stmt, to) {
                        return twin_std_macro(word);
                    }
                    let before = stmt[..from].trim_end();
                    let after = stmt[to..].trim_start();
                    let method = before.ends_with('.') && after.starts_with('(');
                    if method {
                        return self.callee_owner_free(word, None, 0);
                    }
                    // A call written inline in an argument
                    // (`d.items.extend(make_bag(20).items)`) is judged like
                    // a let-bound one (#19377): its callee must be resolvable
                    // and owner-free, and not a local closure.
                    if word != binding
                        && (twin_call_follows(word, after)
                            || twin_parenthesized_call(before, after))
                        && !twin_keyword_before_paren(word)
                        // A tuple-struct or variant constructor (`EmbSku(..)`)
                        // has no body to run the owner; its arguments are
                        // scanned as part of this statement.
                        // A local closure bound to an uppercase name is
                        // still judged.
                        // An all-caps name (`MAKE`) is a const or static,
                        // possibly a fn pointer, not a constructor.
                        && !(word.starts_with(char::is_uppercase)
                            && word.contains(char::is_lowercase)
                            && self.bodies(word).is_empty()
                            && !self.is_local(word))
                    {
                        return !self.is_local(word)
                            && self.callee_owner_free(word, twin_path_qualifier(stmt, from), 0);
                    }
                    // Any other binding the statement feeds into the twin
                    // (`d.items.extend(e.items)`) must be independent too.
                    word == binding
                        || matches!(
                            word,
                            "let"
                                | "mut"
                                | "ref"
                                | "move"
                                | "if"
                                | "else"
                                | "match"
                                | "for"
                                | "in"
                                | "while"
                                | "loop"
                                | "return"
                                | "true"
                                | "false"
                                | "as"
                                | "self"
                                | "crate"
                                | "super"
                                | "std"
                                | "core"
                        )
                        || twin_path_step(before)
                        || after.starts_with(['(', '!'])
                        || after.starts_with("::")
                        || !word.starts_with(|c: char| c.is_lowercase() || c == '_')
                        || !self.is_local(word)
                        || self.binding_independent(word, depth + 1)
                }) && self.operators_owner_free(stmt))
        });
        if !method_free {
            return false;
        }
        let rhs_base = window[live_at..]
            .find(rhs.trim_start())
            .map(|rel| live_at + rel)
            .unwrap_or(live_at);
        self.rhs_independent(&rhs, depth, rhs_base)
    }

    /// The last statement after `live_at`, at the declaration's own block
    /// depth, that replaces the whole compared field: `binding.path.clear()`
    /// (no right-hand side) or `binding.path = rhs`. A rewrite inside a
    /// nested block (`if`, a loop, a closure) may not run, so it is ignored.
    fn field_rewrite(
        &self,
        window: &str,
        live_at: usize,
        binding: &str,
    ) -> Option<(usize, Option<String>)> {
        let depth_at = |at: usize| {
            window[..at].chars().fold(0i64, |depth, ch| match ch {
                '{' => depth + 1,
                '}' => depth - 1,
                _ => depth,
            })
        };
        let decl_depth = depth_at(live_at);
        let place = format!("{binding}.{}", self.path);
        let mut found = None;
        for (at, _) in window.match_indices(&place) {
            if at <= live_at {
                continue;
            }
            let before = window[..at].trim_end();
            let after = &window[at + place.len()..];
            if window[..at].chars().next_back().is_some_and(twin_ident)
                || after.starts_with(twin_ident)
                || !(before.is_empty() || before.ends_with([';', '{', '}']))
                || depth_at(at) != decl_depth
            {
                continue;
            }
            let after = after.trim_start();
            if let Some(rest) = after.strip_prefix(".clear()")
                && rest.trim_start().starts_with(';')
            {
                found = Some((at, None));
            } else if let Some(indexed) = after
                .strip_prefix('[')
                .and_then(|rest| rest.split_once(']'))
                && twin_numeric_literal(indexed.0.trim())
                && let Some(rhs) = indexed.1.trim_start().strip_prefix('=')
                && !rhs.starts_with(['=', '>'])
            {
                found = Some((
                    at,
                    Some(rhs.split(';').next().unwrap_or_default().to_string()),
                ));
            } else if let Some(rhs) = after.strip_prefix('=')
                && !rhs.starts_with(['=', '>'])
            {
                found = Some((
                    at,
                    Some(rhs.split(';').next().unwrap_or_default().to_string()),
                ));
            }
        }
        found
    }

    /// Every `&mut binding` in `text` must be an argument of a call to a
    /// function that never reaches the owner.
    fn escapes_independent(&self, text: &str, binding: &str) -> bool {
        let needle = "&mut ";
        text.match_indices(needle).all(|(at, _)| {
            let rest = &text[at + needle.len()..];
            let Some(after) = rest.trim_start().strip_prefix(binding) else {
                return true;
            };
            if after.starts_with(twin_ident) {
                return true;
            }
            // The innermost unclosed `(` before the borrow names the callee.
            let mut open = 0usize;
            let mut at_paren = None;
            for (pos, ch) in text[..at].char_indices().rev() {
                match ch {
                    ')' => open += 1,
                    '(' if open > 0 => open -= 1,
                    '(' => {
                        at_paren = Some(pos);
                        break;
                    }
                    ';' | '{' | '}' => break,
                    _ => {}
                }
            }
            let Some(paren) = at_paren else {
                return false;
            };
            let name: String = text[..paren]
                .chars()
                .rev()
                .take_while(|c| twin_ident(*c))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            !name.is_empty()
                && !self.is_local(&name)
                && self.callee_owner_free(&name, twin_path_qualifier(text, paren - name.len()), 0)
        })
    }

    /// Whether the test declares `name` as a local shadow (a nested `fn`, a
    /// closure or a `let` binding), which hides a same-named crate helper.
    fn is_local(&self, name: &str) -> bool {
        self.is_local_shadow_at(name, usize::MAX)
    }

    fn is_local_shadow_at(&self, name: &str, call_at: usize) -> bool {
        let masked = mask_comments_and_strings(&self.test.body);
        twin_declares(&masked, name)
            || twin_resolve::twin_local_fn_body_at(&self.test.body, name, call_at).is_some()
            || twin_resolve::twin_local_closure_rhs_at(&self.test.body, name, call_at).is_some()
    }

    fn bodies(&self, name: &str) -> std::rc::Rc<Vec<String>> {
        if let Some(found) = self.body_cache.borrow().get(name) {
            return std::rc::Rc::clone(found);
        }
        let found = std::rc::Rc::new((self.callee_bodies)(name));
        self.body_cache
            .borrow_mut()
            .insert(name.to_string(), std::rc::Rc::clone(&found));
        found
    }

    fn callee_lookup_key(
        &self,
        name: &str,
        qualifier: Option<&str>,
        depth: usize,
        call_at: usize,
    ) -> String {
        if let Some(ty) = qualifier.filter(|ty| ty.chars().next().is_some_and(char::is_uppercase)) {
            format!("{ty}::{name}")
        } else {
            twin_resolve::twin_callee_lookup_key_at(&self.test.body, name, call_at, depth == 0)
        }
    }

    /// Whether every same-crate function a call to `name` can reach is free
    /// of an owner call, itself and (two levels deeper) through the
    /// functions it calls. `qualifier` is the type named in the call's path
    /// (`Bag` in `Bag::new()`): a std type's function never maps to a crate
    /// body, and a crate type resolves to its own associated functions
    /// (falling back to every same-named function when none is declared on
    /// it, as for a trait path). A name with no resolvable body (an import
    /// alias, an external or trait-provided function) is unresolved unless it
    /// is a std name. The owner named as a bare path (a function pointer)
    /// counts as a call.
    fn callee_owner_free(&self, name: &str, qualifier: Option<&str>, depth: usize) -> bool {
        self.callee_owner_free_on(name, qualifier, depth, &[], usize::MAX, &mut Vec::new())
    }

    fn callee_owner_free_on(
        &self,
        name: &str,
        qualifier: Option<&str>,
        depth: usize,
        call_args: &[String],
        call_at: usize,
        stack: &mut Vec<String>,
    ) -> bool {
        if name == self.owner {
            return false;
        }
        let key = self.callee_lookup_key(name, qualifier, depth, call_at);
        // A std type's function never maps to a crate body, unless the crate
        // declares a type of that name with that function (`crate::Vec::new`).
        if qualifier.is_some_and(twin_std_type) && self.bodies(&key).is_empty() {
            return true;
        }
        // A call already being judged adds nothing new.
        if stack.contains(&key) {
            return true;
        }
        let mut bodies = self.bodies(&key);
        if bodies.is_empty() && qualifier.is_some() {
            bodies = self.bodies(name);
        }
        if bodies.is_empty() {
            // A std method may still run a crate trait impl under another
            // name (`collect` runs `from_iter`).
            return twin_std_name(name)
                && twin_dispatched_names(name).iter().all(|dispatched| {
                    self.named_bodies_owner_free(dispatched, depth, call_args, stack)
                });
        }
        if depth >= 2 {
            return false;
        }
        let specialized = bodies
            .iter()
            .map(|body| twin_resolve::twin_body_for_literal_args(body, call_args))
            .collect::<Vec<_>>();
        stack.push(key);
        let free = self.bodies_owner_free(&specialized, depth, call_args, stack);
        stack.pop();
        free
    }

    /// Whether every crate body named `name` (an operator or a dispatched
    /// trait method) is free of the owner; no such body is free.
    fn named_bodies_owner_free(
        &self,
        name: &str,
        depth: usize,
        call_args: &[String],
        stack: &mut Vec<String>,
    ) -> bool {
        if stack.iter().any(|key| key == name) {
            return true;
        }
        let bodies = self.bodies(name);
        if bodies.is_empty() {
            return true;
        }
        if depth >= 2 {
            return false;
        }
        stack.push(name.to_string());
        let free = self.bodies_owner_free(&bodies, depth, call_args, stack);
        stack.pop();
        free
    }

    /// Whether `bodies` never name the owner, call only owner-free functions,
    /// invoke only std macros and use only owner-free operator overloads.
    fn bodies_owner_free(
        &self,
        bodies: &[String],
        depth: usize,
        call_args: &[String],
        stack: &mut Vec<String>,
    ) -> bool {
        bodies.iter().all(|body| {
            let masked = mask_comments_and_strings(body);
            let calls_free = twin_tokens(&masked).into_iter().all(|(from, to)| {
                let word = &masked[from..to];
                if masked[..from].trim_end().ends_with("fn") {
                    return true;
                }
                if word == self.owner {
                    return false;
                }
                if twin_macro_call(&masked, to) {
                    return twin_std_macro(word);
                }
                let called = twin_call_follows(word, &masked[to..])
                    || twin_parenthesized_call(&masked[..from], &masked[to..]);
                let nested_args = if called {
                    twin_resolve::twin_call_site_args(&masked, from, word)
                } else {
                    Vec::new()
                };
                !called
                    || self.callee_owner_free_on(
                        word,
                        twin_path_qualifier(&masked, from),
                        depth + 1,
                        &nested_args,
                        usize::MAX,
                        stack,
                    )
            });
            calls_free
                && twin_operator_methods(&masked)
                    .into_iter()
                    .all(|method| self.named_bodies_owner_free(method, depth + 1, call_args, stack))
        })
    }

    /// Whether every operator overload `text` may dispatch to is owner-free.
    fn operators_owner_free(&self, text: &str) -> bool {
        let mut stack = Vec::new();
        twin_operator_methods(text)
            .into_iter()
            .all(|method| self.named_bodies_owner_free(method, 0, &[], &mut stack))
    }

    /// Whether a right-hand side is a struct literal, `vec![..]` or a call
    /// whose callees never reach the owner, every call argument and receiver
    /// binding of which is itself independent.
    fn rhs_independent(&self, rhs: &str, depth: usize, rhs_base: usize) -> bool {
        let rhs = super::match_transfer::strip_outer_parens(rhs);
        // A plain numeric literal (`20`, `20u32`, `1.5`) is independent; a
        // range (`0..n`) or a method on a literal (`1.max(n)`) is not.
        if twin_numeric_literal(rhs) || twin_resolve::twin_static_numeric_expr(rhs) {
            return true;
        }
        let first = rhs.chars().next();
        if rhs.is_empty()
            || !first.is_some_and(|ch| ch.is_alphabetic() || matches!(ch, '_' | '['))
            || rhs.contains('|')
            || !self.operators_owner_free(rhs)
            || twin_tokens(rhs).iter().any(|&(from, to)| {
                matches!(
                    &rhs[from..to],
                    "if" | "match" | "loop" | "while" | "unsafe" | "move" | "for" | "let"
                )
            })
        {
            return false;
        }
        let masked = mask_comments_and_strings(&self.test.body);
        twin_tokens(rhs).into_iter().all(|(from, to)| {
            let word = &rhs[from..to];
            let before = rhs[..from].trim_end();
            let after = rhs[to..].trim_start();
            if twin_macro_call(rhs, to) {
                return twin_std_macro(word);
            }
            if word.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return true;
            }
            if twin_call_follows(word, after) || twin_parenthesized_call(before, after) {
                let method = before.ends_with('.');
                let qualified = before.ends_with("::");
                let call_args = twin_resolve::twin_call_site_args(rhs, from, word);
                // A local `fn` or closure shadows a same-named crate helper.
                let call_at = rhs_base.saturating_add(from);
                if !method && !qualified && self.is_local_shadow_at(word, call_at) {
                    if let Some(body) =
                        twin_resolve::twin_local_fn_body_at(&self.test.body, word, call_at)
                    {
                        let body = twin_resolve::twin_body_for_literal_args(&body, &call_args);
                        let mut stack = Vec::new();
                        return self.bodies_owner_free(&[body], 0, &call_args, &mut stack);
                    }
                    if let Some(closure_rhs) =
                        twin_resolve::twin_local_closure_rhs_at(&self.test.body, word, call_at)
                    {
                        return self.rhs_independent(
                            &closure_rhs,
                            depth,
                            rhs_base.saturating_add(from),
                        );
                    }
                    return false;
                }
                let mut stack = Vec::new();
                return self.callee_owner_free_on(
                    word,
                    twin_path_qualifier(rhs, from),
                    0,
                    &call_args,
                    call_at,
                    &mut stack,
                );
            }
            // The owner named without a call is a function pointer.
            if word == self.owner {
                return false;
            }
            // A plain binding (alias, argument or receiver) is judged
            // transitively; fields, paths and constants are not bindings.
            if !twin_path_step(before) && self.owner_fed.contains_key(word) {
                return false;
            }
            let declared = !twin_path_step(before)
                && word
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_lowercase() || c == '_')
                && twin_declares(&masked, word);
            // Rebound aliases after this `let` are visible at the assertion read.
            !declared || self.binding_independent_at(word, depth + 1, usize::MAX)
        })
    }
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
pub(super) fn test_is_should_panic(test: &TestSummary) -> bool {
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
        // #19658: the whole binding as a later argument of a formatting or
        // assertion macro (`format!("{:?}", c)`) is taken by reference.
        let before = window[..at].trim_end();
        if before.ends_with(',')
            && read_only_macro_argument(before)
            && [",", ")", "}", "]"]
                .iter()
                .any(|ok| after.trim_start().starts_with(ok))
        {
            return true;
        }
        let Some(rest) = after.strip_prefix(field.as_str()) else {
            return false;
        };
        if rest.starts_with(ident) {
            return false;
        }
        // #19658: a literal index (`binding.path[0]`) is judged like the
        // bare field: what follows it decides whether it is a read.
        let indexed = literal_index_rest(rest);
        let rest = indexed.unwrap_or(rest);
        match rest.strip_prefix('.') {
            Some(method) => [
                "len(",
                "is_empty(",
                "iter(",
                "first(",
                "last(",
                "get(",
                "contains(",
                "as_slice(",
            ]
            .iter()
            .any(|read| method.starts_with(read)),
            None => {
                // Allowlist what may follow a bare `binding.path`, and what
                // may precede it. Indexing, assignment, compound assignment,
                // `&mut` / `ref mut` borrows (possibly parenthesized) and
                // place-taking macros (`write!(o.log, ..)`) may rewrite it;
                // only a statement end, a comparison, a shared borrow or an
                // assertion argument is a read. A literal-indexed element
                // on the right of `=` (`let f = o.log[0];`) is a copy: a
                // non-`Copy` element cannot be moved out of an index. A
                // `ref` pattern (`let ref mut f = o.log[0];`) aliases it.
                let pre = window[..at].trim_end();
                let next = rest.trim_start();
                let shared_borrow = pre.ends_with('&') && !pre.ends_with("&&");
                let assert_argument = pre.strip_suffix('(').is_some_and(|before| {
                    before.trim_end().strip_suffix('!').is_some_and(|name| {
                        let name = name.rsplit(|ch: char| !ident(ch)).next().unwrap_or("");
                        name.starts_with("assert") || name.starts_with("debug_assert")
                    })
                });
                // #19658: a later argument of a formatting or assertion
                // macro (`format!("{:?}", o.log)`) is taken by reference.
                let macro_argument = pre.ends_with(',') && read_only_macro_argument(pre);
                let compared = next.starts_with("==")
                    || next.starts_with("!=")
                    || ((next.starts_with('<') || next.starts_with('>'))
                        && !next.starts_with("<<")
                        && !next.starts_with(">>")
                        && !next.starts_with("<=")
                        && !next.starts_with(">="));
                !pre.ends_with("ref mut")
                    && !pre.ends_with("&mut")
                    && ((next.starts_with(';')
                        && (!pre.ends_with('=')
                            || (indexed.is_some() && !binds_by_reference(pre))))
                        || compared
                        || ((shared_borrow || assert_argument || macro_argument)
                            && [",", ")", "}", "]"].iter().any(|ok| next.starts_with(ok))))
            }
        }
    })
}

/// Whether the statement that `pre` ends binds its right-hand side through a
/// `ref` pattern (`let ref mut first = `), which aliases instead of copying.
fn binds_by_reference(pre: &str) -> bool {
    let statement = pre
        .rfind([';', '{', '}'])
        .map_or(pre, |end| &pre[end + 1..]);
    statement
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(|word| word == "ref")
}

/// What follows a literal index `[N]` at the start of `rest`, if `rest`
/// starts with one (`[0]`, `[ 12 ]`).
fn literal_index_rest(rest: &str) -> Option<&str> {
    let inner = rest.strip_prefix('[')?;
    let close = inner.find(']')?;
    let index = inner[..close].trim();
    (!index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| &inner[close + 1..])
}

/// The macros whose later arguments (after the first comma) are only read:
/// formatting macros take their arguments by reference, and so do the
/// assertion macros. `write!`/`writeln!` take a place first, which is not a
/// later argument.
const READ_ONLY_ARGUMENT_MACROS: &[&str] = &[
    "format",
    "format_args",
    "print",
    "println",
    "eprint",
    "eprintln",
    "write",
    "writeln",
    "panic",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// Whether the masked code `before`, which ends with the comma before an
/// operand, leaves that operand as a top-level argument of a macro in
/// [`READ_ONLY_ARGUMENT_MACROS`] (`format!("{:?}", ` before `o.log`).
fn read_only_macro_argument(before: &str) -> bool {
    let mut depth = 0usize;
    for (at, ch) in before.char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' => {
                if depth > 0 {
                    depth -= 1;
                    continue;
                }
                let Some(name) = before[..at].trim_end().strip_suffix('!') else {
                    return false;
                };
                let name = name
                    .rsplit(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .next()
                    .unwrap_or("");
                return READ_ONLY_ARGUMENT_MACROS.contains(&name);
            }
            ';' if depth == 0 => return false,
            _ => {}
        }
    }
    false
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
    fresh_field_projection: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    collection_binding_reaches: &dyn Fn(&TestSummary, &OracleFact, &str) -> bool,
) -> RevealAssertionAnalysis {
    let changed_default = untaken_default::ChangedDefault::read(probe);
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
        let mut variants = match_arm_variant_tokens(analysis_expression);
        // #20413: a result-side variant another arm or return site of the
        // owner also yields does not name this arm.
        variants.retain(|variant| {
            !return_admission
                .arm_result_variants_shared
                .contains(variant)
        });
        variants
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
    // Only an arithmetic value's operand literals are withheld: a wrapped
    // literal (`Some(100)`) still spells the value, and a comparison's
    // literal (`x > 101`) is the boundary input a test names to probe it.
    // The changed text decides, not the analysis expression, which may be
    // a whole enclosing literal whose sibling field computes (`Pt { x: a +
    // 1, y: 100 }` with only `y: 100,` changed).
    let operand_literal_tokens: Vec<String> = if matches!(
        probe.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    ) && is_arithmetic_value(&probe.expression)
    {
        let changed_tokens = extract_identifier_tokens(&probe.expression);
        let value_tokens = literal_value_tokens(&probe.expression);
        owner_scoped_tokens
            .iter()
            .filter(|token| token.starts_with(|ch: char| ch.is_ascii_digit()))
            .filter(|token| changed_tokens.contains(token))
            .filter(|token| !value_tokens.contains(token))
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
            // #10479: the folded value of the changed expression is the
            // probe's own value token, so an exact-value assertion bound to
            // the owner's result and carrying the folded literal confirms
            // observation, as an unrewritten literal of three or more digits
            // already does (RIPR-SPEC-0158). The before spelled the same
            // value, so the subtraction above dropped it; the fold is derived
            // from the changed expression, not shared with the before.
            for token in super::value_transfer::fold_literal_integer(analysis_expression)
                .into_iter()
                .flat_map(|folded| extract_identifier_tokens(&folded))
            {
                if !delta.contains(&token) {
                    delta.push(token);
                }
            }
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
    // #18663: the variant a one-line swap at an `error_path` exit removed.
    // The paired old line must itself be an exact construction of the SAME
    // enum with a DIFFERENT variant. Whether a test's input reaches the
    // changed line is decided per test (`removed_exit_entered`).
    // #20036: the same line's `return_value` probe reads the same swap.
    let removed_variant_exit = matches!(
        probe.family,
        ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
    )
    .then(|| {
        let qualifier = error_construction_qualifier.as_deref()?;
        let variant = error_construction_variant.as_deref()?;
        let removed = probe.before.as_deref().and_then(error_path_variant_path)?;
        let mut segments = removed.rsplit("::");
        let removed_variant = segments.next()?;
        (segments.next()? == qualifier && removed_variant != variant)
            .then(|| (qualifier.to_string(), removed_variant.to_string()))
    })
    .flatten();
    let removed_variant_exit_payload = removed_variant_exit
        .as_ref()
        .zip(probe.before.as_deref())
        .and_then(|((qualifier, variant), before)| {
            // An unreadable payload (a string, a char, a comment inside it) is
            // kept as text no pin can equal, so only a wildcard pin reads it.
            variant_payload(before, qualifier, variant).unwrap_or_else(|| Some("?".to_string()))
        });
    // #20083: both texts, since the analysis expression may be the whole
    // enclosing literal of a changed field, and the removed text, since a
    // pin of the old value discriminates as well.
    // Sorted: `confirming_digit_words` looks values up by binary search.
    let mut changed_floats: Vec<f64> = [probe.expression.as_str(), analysis_expression]
        .into_iter()
        .chain(probe.before.as_deref())
        .flat_map(changed_number_values)
        .collect();
    changed_floats.sort_by(f64::total_cmp);
    let match_context = RevealMatchContext {
        confirmation_tokens: delta_tokens.as_deref(),
        probe_tokens: &probe_tokens,
        changed_floats: &changed_floats,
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
        arm_float_change: return_admission.arm_float_change,
        arm_float_blind: false,
        arm_inputs_readable: false,
        arm_pattern_pinned: false,
        arm_lent_selected: false,
        owner_scoped_tokens: &owner_scoped_tokens,
        operand_literal_tokens: &operand_literal_tokens,
        owner_shadowed: false,
        proximity_token_withheld: false,
        sibling_excluded: false,
        owner_pin_required,
        removed_variant_arm: removed_variant
            .as_deref()
            .zip(arm_selector.filter(|_| matches!(probe.family, ProbeFamily::ErrorPath))),
        removed_variant_exit: removed_variant_exit
            .as_ref()
            .map(|(qualifier, variant)| (qualifier.as_str(), variant.as_str())),
        removed_variant_exit_payload: removed_variant_exit_payload.as_deref(),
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
    // #17154: changed fields whose initializer is a record literal.
    let nested_fields = super::nested_record_read::nested_record_fields(probe);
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
    // #18866: the operand positions a changed tuple-struct constructor of
    // the owner's own type moved (`Size(n * 1024, n + 1)` moves `1` only).
    let tuple_operands = override_owner
        .and_then(|owner| tuple_operand_read::changed_tuple_operands(probe, owner.impl_type()));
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
    let mut strongest_is_constant_receipt = false;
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
    // #18943: a proximity-only test's shared token was refused as a
    // return-value confirmation, so the summary can say why.
    let mut proximity_token_named_expression = false;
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
        // #18943: `proximity_may_reach_owner` stays true for any unindexed
        // lowercase call (`units.len()`), so a same-file test calling no
        // indexed function still credits strength above. Its shared token
        // (a crate constant the owner uses) must not also confirm that its
        // assertion observes the owner's result, while another related test
        // reaches the owner by a call. Only constant-like tokens are refused,
        // so the established same-file credit through other names stays
        // (#4486, #9167). Share the opaque-macro allowances of
        // `unrelated_proximity`; shared-variant probes keep their own gate.
        let proximity_token_withheld = matches!(probe.family, ProbeFamily::ReturnValue)
            && owner_reaching_related
            && !names_shared_variant
            && is_proximity_only(*reason)
            && !reaching_test_has_opaque_macro
            && !invokes_opaque_macro(&test.body)
            // A same-file helper or wrapper with a name path to the owner
            // runs it: `assert_eq!(helper(&Size(MIB)), true)` keeps its
            // confirmation (#18943 review).
            && !(return_admission.proximity_calls_owner_reaching)(test);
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
        let tolerance_candidates: Vec<OracleFact> =
            if matches!(probe.family, ProbeFamily::ReturnValue) {
                (return_admission.tolerance_pins)(test)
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
                || fresh_field_projection(test, assertion)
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
            .chain(tolerance_candidates.iter())
            .collect();
        let refused_here = assertions.len()
            != test.assertions.len().saturating_sub(literal_only)
                + claims_candidates.len()
                + tolerance_candidates.len();
        // #6929: a refusal only says "the assertion's context is
        // unestablished" for the changed owner when the refused assertion
        // could call it. An assertion that calls only a namesake of a free
        // owner (`Other::parse(..)` beside the changed `parse`) keeps its
        // row's refusal tag but does not supply that reason.
        let namesake_refusals = if refused_here && return_admission.owner_is_free_function {
            let owner_name = match_context.owner_callee.unwrap_or("");
            test.assertions
                .iter()
                .filter(|assertion| !constant_only_assertion(assertion))
                .filter(|assertion| !(return_admission.assertion_admitted)(test, assertion))
                .filter(|assertion| {
                    super::assertion_calls_only_a_free_function_namesake(
                        &assertion.text,
                        owner_name,
                        true,
                    )
                })
                .count()
        } else {
            0
        };
        refused_context |= refused_here
            && assertions.len() + namesake_refusals
                != test.assertions.len().saturating_sub(literal_only)
                    + claims_candidates.len()
                    + tolerance_candidates.len();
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
        // #17829: a name bound by a literal-range `for`, or inside its body,
        // holds a value ripr has not read. The test's own `let ages = ..`
        // there is not the owner's `ages`, so the spelling confirms nothing.
        let loop_names = crate::analysis::syntax::names_bound_in_literal_range_loops(&test.body);
        let outside_loop_tokens: Vec<String> = match_context
            .probe_tokens
            .iter()
            .filter(|token| !loop_names.contains(token))
            .cloned()
            .collect();
        let match_context = RevealMatchContext {
            probe_tokens: if loop_names.is_empty() {
                match_context.probe_tokens
            } else {
                &outside_loop_tokens
            },
            arm_selector,
            arm_inputs_readable: arm_selector.is_some_and(|selector| {
                selector.observed_inputs(test).is_some() && !selector.binds_owner_result(test)
            }),
            owner_shadowed: match_context
                .owner_callee
                .is_some_and(|owner| test_body_shadows_owner(test, owner)),
            proximity_token_withheld,
            ..match_context
        };
        // Refusing credit must not manufacture the singleton-test fallback
        // for an otherwise unrelated surviving oracle. A dropped unconditional
        // literal-only assertion (#14968) still counts, so it never hands the
        // fallback to an unrelated sibling assertion; only an assertion or
        // observer that reads the owner's result (`assert!(g(2).is_err())`,
        // `g(2).unwrap_err()`, or a read of `let r = g(2)`) gets the count the
        // test has without the literal.
        // #20176: an assertion on another type's same-named method (#17875)
        // is refused its match below, so it must not take the fallback from
        // the test's observer of the owner either. Only a weak observer gets
        // that count: a smoke `.unwrap()` keeps the weak reading it has
        // without the other assertion, and nothing stronger is raised here.
        let full_assertion_count = test.assertions.len();
        let other_receiver_count = std::cell::OnceCell::new();
        let related_before = related.len();
        for assertion in assertions {
            let other_receiver = if full_assertion_count > 1
                && assertion.strength.rank() <= OracleStrength::Weak.rank()
            {
                *other_receiver_count.get_or_init(|| {
                    test.assertions
                        .iter()
                        .filter(|other| {
                            !constant_only_assertion(other)
                                && (return_admission.assertion_reads_other_receiver_method)(
                                    test, other,
                                )
                        })
                        .count()
                })
            } else {
                0
            };
            let dropped = literal_only + other_receiver;
            let assertion_count = if dropped > 0
                && super::literal_assertion::reads_owner_result(
                    &test.body,
                    assertion,
                    match_context.owner_callee,
                    return_admission.owner_is_free_function,
                ) {
                full_assertion_count.saturating_sub(dropped)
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
                    return_admission.owner_is_free_function,
                );
            // #17829: inside a literal-range loop, a shared name confirms
            // nothing for operands that vary with it (a recursive owner's own
            // name in `for n in 0..=1 { assert_eq!(fact(n), 1) }`). The owner
            // pin reads the range's values and still credits a separating one.
            let range_operands_vary =
                crate::analysis::test_grip_evidence::literal_range_operands_vary(test, assertion);
            let (probe_tokens, owner_scoped_tokens): (&[String], &[String]) = if range_operands_vary
            {
                (&[], &[])
            } else {
                (
                    match_context.probe_tokens,
                    match_context.owner_scoped_tokens,
                )
            };
            let assertion_context = RevealMatchContext {
                probe_tokens,
                owner_scoped_tokens,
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
                removed_variant_selected: removed_variant_exit_pinned(
                    &match_context,
                    assertion,
                    import_defeats_owner,
                    cross_package_defeats_owner,
                ) && (return_admission.removed_exit_entered)(test)
                    && !match_context
                        .removed_variant_exit
                        .is_some_and(|(qualifier, variant)| {
                            test_negates_variant(test, qualifier, variant)
                                || !test_holds_one_assertion(test)
                        })
                    || match_context
                        .removed_variant_arm
                        .is_some_and(|(variant, selector)| {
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
                        }),
                arm_float_blind: match_context.arm_float_change.is_some_and(
                    |(change, standard_equality)| {
                        !match_context.owner_shadowed
                            && !import_defeats_owner
                            && !cross_package_defeats_owner
                            && change.pin_cannot_notice(&assertion.text)
                            && standard_equality(test, assertion)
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
            // #18943: name the refusal only when the shared token is what the
            // proximity-only test lost; an assertion that never named the
            // changed expression keeps the generic unconfirmed wording.
            if proximity_token_withheld && !has_token_match && !owner_bound {
                let (_, unwithheld) = assertion_matches_probe_detail_with_literals(
                    &RevealMatchContext {
                        proximity_token_withheld: false,
                        ..assertion_context
                    },
                    assertion,
                    assertion_count,
                    import_defeats_owner,
                    cross_package_defeats_owner,
                    owner_pinned,
                    owner_bound,
                );
                // #17875: a shared name read off another type's method is
                // refused below for that reason, not for the token.
                proximity_token_named_expression |= unwithheld
                    && !(return_admission.assertion_reads_other_receiver_method)(test, assertion);
            }
            // #17875: the owner's name on a value of another type is that
            // type's method. Its result says nothing about the owner, so the
            // shared name neither matches nor confirms.
            // Nor does a read of the changed field that expects a value neither
            // version's `unwrap_or` default gives: both versions return it.
            let matched = matched
                && !(return_admission.assertion_reads_other_receiver_method)(test, assertion)
                && !changed_default
                    .as_ref()
                    .is_some_and(|default| default.is_not_taken_in(&assertion.text));
            has_token_match &= matched;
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
                    return_admission.callee_bodies,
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
            // #17154: a changed field whose initializer is a record literal
            // (`inner: Inner { x: dx, lift: 1 }`) is not observed by a read
            // that goes on past it to a sub-field the diff left alone
            // (`p.inner.x`). Drop the tokens that name only that unchanged
            // part, keeping the narrowings above, and ask again. Such an
            // assertion's message text never confirms: a remaining token
            // must name something in its compared operands.
            let past_tokens: Vec<&String> = if has_token_match {
                nested_fields
                    .iter()
                    .filter(|nested| {
                        super::nested_record_read::reads_only_past(&assertion.text, nested)
                    })
                    .flat_map(|nested| &nested.past_tokens)
                    .collect()
            } else {
                Vec::new()
            };
            if !past_tokens.is_empty() {
                let narrowed_tokens: Vec<String> = probe_tokens
                    .iter()
                    .filter(|token| {
                        !past_tokens.contains(token)
                            && !foreign_field_reads.contains(token)
                            && !overridden.contains(token)
                    })
                    .cloned()
                    .collect();
                let operands = crate::analysis::extract::assertion_oracle_text(&assertion.text)
                    .map(|text| mask_comments_and_strings(&text))
                    .unwrap_or_default();
                let narrowed = RevealMatchContext {
                    probe_tokens: &narrowed_tokens,
                    ..assertion_context
                };
                has_token_match = narrowed_tokens
                    .iter()
                    .any(|token| contains_as_whole_word(&operands, token))
                    && assertion_matches_probe_detail_with_literals(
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
            // #18866: an assertion that reaches the owner's tuple-struct
            // result only through reads of operands the diff left alone
            // (`Size::kb(2).0` beside a changed operand `1`) compares a value
            // both versions share. A token it shares with the changed line
            // (the type name in `Size::kb`) confirms nothing.
            if has_token_match
                && tuple_operands
                    .as_ref()
                    .zip(match_context.owner_callee)
                    .is_some_and(|(operands, owner)| {
                        tuple_operand_read::reads_only_unchanged_operands(
                            &assertion.text,
                            owner,
                            operands,
                        )
                    })
            {
                has_token_match = false;
            }
            let agreeing_tuple_rule6_withhold =
                (return_admission.agreeing_tuple_token_withhold)(test, assertion);
            if has_token_match && agreeing_tuple_rule6_withhold {
                has_token_match = false;
            }
            // #17327: in a test that calls the owner itself, a shared name
            // confirms a value probe only in an assertion that names a call
            // of the owner or a local that may hold its value there
            // (`let _ = v.is_stable(); assert_eq!(v.major, 1)` does not).
            if has_token_match
                && super::discarded_owner_value::token_match_misses_owner_value(
                    &probe.family,
                    *reason,
                    test,
                    &assertion.text,
                    match_context.owner_callee.map(|name| {
                        super::discarded_owner_value::OwnerName {
                            name,
                            impl_type: override_owner.as_ref().and_then(|owner| owner.impl_type()),
                        }
                    }),
                    super::discarded_owner_value::ReturnedChange {
                        record_field: record_field.is_some(),
                        fields: &override_fields,
                    },
                )
            {
                has_token_match = false;
            }
            // #15274: a return value swapped from one `Enum::Variant` to a
            // sibling (`Level::Trace` -> `Level::Debug`) shares only its
            // enum name with an assertion on a third variant
            // (`assert_eq!(x, Level::Off)`), which fails on both versions.
            // Only an assertion naming the old or new variant confirms.
            if has_token_match
                && probe.family == ProbeFamily::ReturnValue
                && let Some(swapped) = unit_variant_swap_paths(probe)
            {
                // Only the compared operands count: a message or its format
                // arguments (`"{:?}", Level::Debug`) pin nothing.
                let operands = crate::analysis::extract::assertion_oracle_text(&assertion.text)
                    .map(|text| mask_comments_and_strings(&text))
                    .unwrap_or_default();
                let suffixes = swapped.clone().map(|variant| format!("::{variant}"));
                has_token_match = super::enum_variant_values(&operands).iter().any(|path| {
                    swapped.contains(path) || suffixes.iter().any(|suffix| path.ends_with(suffix))
                });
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
                        || expected_operand_rebound_from_owner(
                            &assertion.text,
                            &test.body,
                            owner,
                            free_owner,
                            &|operand| (return_admission.expected_operand_value)(test, operand),
                        )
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
            let compared_with_own_copy = matched
                && !owner_pinned
                && !(return_admission.self_copy_comparison_admitted)(test, assertion)
                && compares_value_with_its_own_copy(&assertion.text);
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
                    collection_binding_reaches,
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
                        owner_field_value_flow(
                            test,
                            assertion,
                            owner,
                            predicate_field,
                            None,
                            &|name| {
                                (return_admission.owner_value_helper_ignores_argument)(test, name)
                            },
                        ) == OwnerValueFlow::Masked
                    })
                    // #17872: the operand carries the value through
                    // arithmetic that collapses both versions to one.
                    // A boolean test of the value (`.is_positive()`) is
                    // capped the same way, by the fold and not by spelling.
                    || (predicate_family
                        && (return_admission.asserted_operand_collapses_change)(test, assertion));
                // #19097: the whole-object effect observer must refuse what
                // the field-collection read refuses: a compared side the
                // owner may have written through a helper inside a struct
                // literal or wrapper call moves with the changed write.
                let effect_side_owner_dependent =
                    field_write
                        .zip(override_owner)
                        .is_some_and(|(path, owner)| {
                            let mode = FieldReadMode {
                                count_reads: matches!(probe.family, ProbeFamily::CallDeletion),
                                append_write: field_collection_write_appends(&probe.expression),
                            };
                            let reads = assertion_field_collection_reads(
                                &assertion.text,
                                path,
                                mode.count_reads,
                                mode.append_write,
                            );
                            field_collection_compared_side_owner_dependent(
                                path,
                                &reads,
                                owner,
                                test,
                                assertion,
                                return_admission.getter_reads_field,
                                return_admission.callee_bodies,
                            ) || field_collection_wrapped_side_owner_dependent(
                                path,
                                mode,
                                owner,
                                test,
                                assertion,
                                return_admission.getter_reads_field,
                                return_admission.callee_bodies,
                            )
                        });
                // #20020: nor can it credit a comparison of values the owner
                // cannot have written: literals, a struct literal of them, or
                // a local bound once to one (`let other = Bag { items:
                // vec![20] }`) and named nowhere else in the test.
                // Only an effect family's credit below reads the answer.
                let effect_operands_owner_independent = is_effect_family(&probe.family)
                    && ((!assertion_outside_test(test, assertion)
                        && owner_independent_operands::compares_only_owner_independent_values(
                            &assertion.text,
                            &test.body,
                        ))
                        // #20024: or inside the one same-file helper the test
                        // calls, with its parameters read at their call sites.
                        || owner_independent_operands::compares_only_owner_independent_values_via_helper(
                            &assertion.text,
                            &test.body,
                            return_admission.callee_bodies,
                        ));
                let effect_observation = if is_effect_family(&probe.family)
                    && assertion.kind == OracleKind::WholeObjectEquality
                {
                    (return_admission.effect_state_carried)(test, assertion)
                } else {
                    EffectObservation::Possible
                };
                let constant_receipt = effect_observation == EffectObservation::ConstantReceipt;
                let direct_collection_read = collection_observer_confirms(
                    &probe.expression,
                    collection_binding_reaches,
                    matches!(probe.family, ProbeFamily::CallDeletion),
                    test,
                    assertion,
                );
                // #16227: an admitted non-reflexive push self-comparison reads the
                // same `&mut` collection the owner mutated; only `side_effect`
                // probes, never `call_deletion` or shape-only credit.
                let self_copy_side_effect_confirmed =
                    matches!(probe.family, ProbeFamily::SideEffect)
                        && (return_admission.self_copy_comparison_admitted)(test, assertion);
                let observation_confirmed = !self_computed
                    && !agreeing_tuple_rule6_withhold
                    && !constant_receipt
                    // Refusal withholds kind-only credit, not an independently
                    // confirmed token. Retain the token path's existing identity gates.
                    && (implicit_observer != Some(false)
                        || (has_token_match
                            && field_write.is_none()
                            && direct_collection_mutation_receiver(&probe.expression).is_none())
                        || field_collection_read
                        || direct_collection_read
                        || self_copy_side_effect_confirmed)
                    && (!confirm_required
                        || self_copy_side_effect_confirmed
                        || (confirms_observation
                            && (direct_collection_read || field_collection_read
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
                                            && !effect_side_owner_dependent
                                            && !effect_operands_owner_independent
                                            && effect_observation == EffectObservation::Possible))))))
                    && (!return_admission.owner_return_pin_required
                        || owner_return_pin_holds(
                            &match_context,
                            assertion,
                            owner_pinned,
                            import_defeats_owner,
                            cross_package_defeats_owner,
                        ))
                    && !owner_value_masked
                    // #17829: the unread inputs of a literal-range loop may
                    // all give the old value too. A deleted call is noticed
                    // whatever value it would have written.
                    && (!range_operands_vary
                        || owner_pinned
                        || matches!(probe.family, ProbeFamily::CallDeletion));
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
                // #18183: a boolean sign test whose both-versions fold
                // differs pins the changed value as exactly as its
                // `assert_eq!(.., true)` twin, so its lexical relational
                // strength rises the same way.
                let sign_test_separates = predicate_family
                    && (return_admission.asserted_operand_separates_change)(test, assertion);
                let mut relative_strength =
                    if strength_raising_pin || bool_field_pin || sign_test_separates {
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
                // An impl method is the only owner a test can call through a
                // type path, so the qualifier of a qualified oracle call
                // names the owner the same way the relation does.
                let owner_impl_type: Option<String> = probe
                    .owner
                    .as_ref()
                    .and_then(|symbol| OwnerCall::from_symbol(&symbol.0))
                    .and_then(|owner| owner.impl_type().map(|ty| ty.to_string()));
                let direct_owner_oracle = !import_defeats_owner
                    && !cross_package_defeats_owner
                    && !match_context.owner_shadowed
                    && match_context.owner_callee.is_some_and(|owner| {
                        assertion_comparison_operands(&assertion.text).is_some_and(|operands| {
                            operands.iter().any(|operand| {
                                operand_reads_owner_call(operand, owner)
                                    // `Some(owner(..))`: a single-argument prelude
                                    // constructor is injective, so the wrapped
                                    // operand still carries the owner call's
                                    // identity, unless the test may rebind it.
                                    || prelude_wrapped_operand(operand, &test.body)
                                        .is_some_and(|inner| operand_reads_owner_call(inner, owner))
                                    // `owner(..) && true`: an identity literal in
                                    // a boolean conjunction leaves the call's
                                    // value as the compared value.
                                    || identity_literal_conjunct(operand)
                                        .is_some_and(|inner| operand_reads_owner_call(inner, owner))
                                    || owner_impl_type.as_deref().is_some_and(|impl_type| {
                                        operand_reads_impl_owner_call(operand, owner, impl_type)
                                    })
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
                            .is_some_and(|operand| {
                                operand_reads_owner_call(&operand, owner)
                                    || prelude_wrapped_operand(&operand, &test.body)
                                        .is_some_and(|inner| operand_reads_owner_call(inner, owner))
                            })
                    });
                // History-sync join: an associated owner called through a module
                // path or a renamed import (`demo::a::C::check(..)`,
                // `D::check(..)`). The operand reader above takes only the bare
                // impl type. Main's direct relation settles what those paths
                // name for the whole test, so it covers this operand exactly
                // when the test spells every owner call the one way it does.
                let path_owner_oracle = *reason == RelationReason::DirectOwnerCall
                    && owner_impl_type.is_some()
                    && !import_defeats_owner
                    && !cross_package_defeats_owner
                    && !match_context.owner_shadowed
                    && match_context.owner_callee.is_some_and(|owner| {
                        let only_path_call = |operand: &str| {
                            super::call_identity::operand_is_the_only_spelled_path_call(
                                operand, &test.body, owner,
                            )
                        };
                        assertion_comparison_operands(&assertion.text).is_some_and(|operands| {
                            operands.iter().any(|operand| only_path_call(operand))
                        }) || crate::analysis::extract::assertion_observed_operand(&assertion.text)
                            .is_some_and(|operand| only_path_call(&operand))
                    });
                // #14562 / #14726: a field probe's sink is the one field the
                // change sets, so an oracle that reads the owner's record
                // through another field does not observe that sink, and no
                // identity route may grant it a sink identity for it. The
                // authority for that reading is the same-test boundary
                // pairing's own refusal (`owner_record_read_masked_anywhere`):
                // a masked reading anywhere masks the whole operand. The lax
                // kept-field reader is not enough: it reports a reach for an
                // oracle that reads the kept field beside a read of another
                // field, which is the shape the fixture forbids.
                //
                // The refusal binds to the two routes that read the owner's
                // record: the direct-owner-call route below and the
                // record-field route further down. Every other route reaches
                // the owner by another shape and keeps its own evidence.
                let constructed_field_sink_identity = match probe.family {
                    ProbeFamily::FieldConstruction => constructed_field.is_none_or(|field| {
                        !match_context.owner_callee.is_some_and(|owner| {
                            owner_record_read_masked_anywhere(test, &assertion.text, owner, field)
                        })
                    }),
                    _ => true,
                };
                let record_field_sink_identity = match probe.family {
                    ProbeFamily::FieldConstruction | ProbeFamily::Predicate => record_field
                        .is_none_or(|field| {
                            !match_context.owner_callee.is_some_and(|owner| {
                                owner_record_read_masked_anywhere(
                                    test,
                                    &assertion.text,
                                    owner,
                                    field,
                                )
                            })
                        }),
                    _ => true,
                };
                let identity = path_owner_oracle
                    || (direct_owner_oracle
                    && matches!(
                        reason,
                        RelationReason::DirectOwnerCall
                            | RelationReason::HelperOwnerCall
                            | RelationReason::AssertionTargetAffinity
                            | RelationReason::OwnerNamedTest
                    )
                    && constructed_field_sink_identity)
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
                    // Composed with swarm's strict owner-result field read
                    // (#15274): `let q = owner(..); assert_eq!(q.total, 7)`
                    // reads the changed field on the owner's own result, the
                    // changed sink, under the same defeats and the #14562
                    // masked-read refusal.
                    || (!import_defeats_owner
                        && !cross_package_defeats_owner
                        && !match_context.owner_shadowed
                        && *reason == RelationReason::DirectOwnerCall
                        // The strict reader resolves the owner call by its
                        // bare name, which names one function only for a free
                        // owner: `foreign::Builder::new()` is another `new`.
                        && probe
                            .owner
                            .as_ref()
                            .is_some_and(|symbol| !symbol.0.contains("::impl "))
                        && match_context.owner_callee.is_some_and(|owner| {
                            let fields: Vec<String> = match probe.family {
                                ProbeFamily::FieldConstruction => {
                                    constructed_field.map(str::to_string).into_iter().collect()
                                }
                                ProbeFamily::ReturnValue => changed_literal_fields(probe)
                                    .map(|fields| {
                                        fields.into_iter().map(|(name, _)| name).collect()
                                    })
                                    .unwrap_or_default(),
                                _ => Vec::new(),
                            };
                            fields.iter().any(|field| {
                                !owner_record_read_masked_anywhere(
                                    test,
                                    &assertion.text,
                                    owner,
                                    field,
                                ) && super::activation::reads_owner_result_field_value(
                                    &test.body,
                                    &assertion.text,
                                    &format!(".{field}"),
                                    owner,
                                )
                            })
                        }))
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
                                owner_field_value_credit_flow(
                                    test,
                                    assertion,
                                    owner,
                                    Some(field),
                                    &|name| {
                                        (return_admission.owner_value_helper_ignores_argument)(
                                            test, name,
                                        )
                                    },
                                ) == OwnerValueFlow::Reaches
                            })
                        })
                        && record_field_sink_identity)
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
                    // #16227 joined with the #12010 identity gate: the
                    // self-copy authority is established from the owner (its
                    // single push into the `&mut Vec<f64>` parameter the test
                    // passes and then compares), so an assertion it admits
                    // is bound to the owner's effect, not to a coincidence.
                    || (return_admission.self_copy_comparison_admitted)(test, assertion)
                    // History-sync join: main's #18183 sign test folds the
                    // one operand that holds the owner call on both versions
                    // and finds the asserted boolean different, so it reads
                    // the owner's own result under the same defeats as the
                    // direct call route.
                    || (sign_test_separates
                        && !import_defeats_owner
                        && !cross_package_defeats_owner
                        && !match_context.owner_shadowed)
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
                    // RIPR-SPEC-0094 (#6297, #7063) is a confirmation rule: a
                    // test related only by file or module proximity cannot
                    // confirm while another related test reaches the owner.
                    // The #12010 identity gate must not resurrect that
                    // withheld oracle, so the proximity route carries its own
                    // binding: the oracle must call the owner result itself,
                    // exactly as a direct or helper relation requires.
                    || (is_proximity_only(*reason)
                        && oracle_binds_sink_identity(
                            &assertion.text,
                            &test.body,
                            match_context.owner_callee,
                            return_admission.owner_is_free_function,
                        )
                        && (return_admission.proximity_may_reach_owner)(test));
                // #14206: relative to this probe, an assertion that drops the
                // owner call's value is no stronger than a smoke check.
                if owner_value_masked && relative_strength.rank() > OracleStrength::Weak.rank() {
                    relative_strength = OracleStrength::Weak;
                }
                // An established constant receipt cannot displace an independently
                // observing assertion. Among possible observers rank strength
                // first, then confirmation, then the imported observer identity,
                // and retain all of them on that same row.
                let prefer = if matched_any && constant_receipt != strongest_is_constant_receipt {
                    strongest_is_constant_receipt
                } else {
                    (
                        relative_strength.rank(),
                        observation_confirmed,
                        observation_confirmed && identity,
                    ) > (
                        strongest.rank(),
                        strongest_observation_confirmed,
                        strongest_observation_confirmed && strongest_identity,
                    )
                };
                if prefer {
                    strongest_is_constant_receipt = constant_receipt;
                    strongest = relative_strength.clone();
                    strongest_kind = assertion.kind.clone();
                    strongest_proximity_only = is_proximity_only(*reason);
                    strongest_observation_confirmed = observation_confirmed;
                    strongest_identity = identity;
                    strongest_reason = Some(*reason);
                    strongest_owner_value_masked = owner_value_masked;
                }
                matched_any = true;
                related.push(RelatedTest {
                    name: test.name.clone(),
                    file: test.file.clone(),
                    line: test.start_line,
                    oracle: Some(assertion.text.clone()),
                    oracle_kind: assertion.kind.clone(),
                    oracle_strength: relative_strength,
                    relation_reason,
                    relation_confidence,
                    miss: (constant_receipt
                        || owner_value_masked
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
        proximity_token_withheld: proximity_token_named_expression,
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
    let (spelled, named_any) = scan_variant_paths(text, qualifier, variant);
    named_any && !spelled
}

/// Whether `text` spells the path `<qualifier>::<variant>` outside strings
/// and comments (#18663).
fn spells_variant_path(text: &str, qualifier: &str, variant: &str) -> bool {
    scan_variant_paths(text, qualifier, variant).0
}

/// `(spells <qualifier>::<variant>, spells any <qualifier>::<segment>)`.
fn scan_variant_paths(text: &str, qualifier: &str, variant: &str) -> (bool, bool) {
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
            return (true, true);
        }
        named_any = true;
    }
    (false, named_any)
}

/// #18663: an exact error-variant assertion whose compared operands spell
/// the removed variant as `<qualifier>::<variant>` and call the owner by its
/// bare name. The pin passes on the old owner and, because the owner's input
/// reaches the changed line (`removed_exit_entered`, checked by the caller),
/// fails on the new one. A negative assertion
/// is not an `exact_error_variant` oracle (it reads as an inequality), and a
/// variant spelled without its enum path names no established enum.
fn removed_variant_exit_pinned(
    context: &RevealMatchContext,
    assertion: &OracleFact,
    import_defeats_owner: bool,
    cross_package_defeats_owner: bool,
) -> bool {
    let (Some((qualifier, variant)), Some(owner)) =
        (context.removed_variant_exit, context.owner_callee)
    else {
        return false;
    };
    if !matches!(assertion.kind, OracleKind::ExactErrorVariant)
        || import_defeats_owner
        || cross_package_defeats_owner
        || context.owner_shadowed
    {
        return false;
    }
    // The variant must sit in the compared operands, not in a diagnostic
    // message argument.
    let Some(operands) = crate::analysis::extract::assertion_oracle_text(&assertion.text) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(&operands);
    let Some((_, expected)) = owner_result_operands(&masked, owner) else {
        return false;
    };
    // An or-pattern or guard (`Err(E::Other | E::Code(_))`) also accepts the
    // new variant, so it does not pin the removed one.
    // The payload is read from the unmasked operand: masking blanks a string
    // or char payload, which would then read as an empty one.
    let raw_expected = (expected.as_ptr() as usize)
        .checked_sub(masked.as_ptr() as usize)
        .and_then(|from| operands.get(from..from + expected.len()));
    let Some(raw_expected) = raw_expected else {
        return false;
    };
    let pinned = variant_payload(raw_expected, qualifier, variant);
    !expected.contains('|')
        && !contains_as_whole_word(expected, "if")
        && spells_variant_path(expected, qualifier, variant)
        && expected_is_the_bare_variant(expected, qualifier, variant, pinned.as_ref())
        && pinned_payload_matches(pinned, context.removed_variant_exit_payload)
}

/// #18663: whether the expected operand is the variant and nothing else:
/// `Err(<path>::Enum::Variant<payload>)` or `<path>::Enum::Variant<payload>`.
/// An adapter on it (`Err(E::Code(8)).or(Ok(1))`) evaluates to another value,
/// so the variant's text alone does not show what the assertion compares.
fn expected_is_the_bare_variant(
    expected: &str,
    qualifier: &str,
    variant: &str,
    pinned: Option<&Option<String>>,
) -> bool {
    let Some(payload) = pinned else {
        return false;
    };
    let text: String = expected.chars().filter(|ch| !ch.is_whitespace()).collect();
    let inner = text
        .strip_prefix("Err(")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(text.as_str());
    let tail = format!("{qualifier}::{variant}{}", payload.as_deref().unwrap_or(""));
    inner.strip_suffix(tail.as_str()).is_some_and(|path| {
        path.is_empty()
            || (path.ends_with("::")
                && path
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | ':')))
    })
}

/// The payload text that follows the first `<qualifier>::<variant>` in
/// `text`, with whitespace removed: `Some(Some("(8)"))` for `E::Code(8)`,
/// `Some(None)` for a unit spelling, `None` when the path is not spelled or
/// its payload does not close.
fn variant_payload(text: &str, qualifier: &str, variant: &str) -> Option<Option<String>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut start = 0;
    while let Some(found) = masked.get(start..)?.find(qualifier) {
        let at = start + found;
        start = at + qualifier.len();
        if masked.get(..at)?.chars().next_back().is_some_and(is_ident) {
            continue;
        }
        let Some(rest) = masked.get(start..)?.trim_start().strip_prefix("::") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix(variant) else {
            continue;
        };
        if rest.chars().next().is_some_and(is_ident) {
            continue;
        }
        let rest = rest.trim_start();
        let Some(open) = rest.chars().next().filter(|ch| matches!(ch, '(' | '{')) else {
            return Some(None);
        };
        let close = if open == '(' { ')' } else { '}' };
        let mut depth = 0usize;
        for (index, ch) in rest.char_indices() {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    // Masking blanks a string, a char or a comment to spaces,
                    // so a payload that held one would read as empty. Such a
                    // payload is not read at all.
                    let from = masked.len().checked_sub(rest.len())?;
                    let span = rest.get(..=index)?;
                    if text.get(from..from + span.len()) != Some(span) {
                        return None;
                    }
                    let payload: String = span.chars().filter(|ch| !ch.is_whitespace()).collect();
                    return Some(Some(payload));
                }
            }
        }
        return None;
    }
    None
}

/// #18663: whether a pin's payload cannot disagree with the payload the
/// removed exit built. A unit pin of a unit exit, a wildcard-only payload
/// (`Code(_)`, `Code(..)`), or the same payload spelled from integer literals
/// only. Any other payload (a different value, a name, an expression) may
/// fail on the old exit too, so it is not read.
fn pinned_payload_matches(pinned: Option<Option<String>>, removed: Option<&str>) -> bool {
    match (pinned, removed) {
        (Some(None), None) => true,
        (Some(Some(pinned)), Some(removed)) => {
            let wildcard = pinned.contains(['_', '.'])
                && pinned
                    .chars()
                    .all(|ch| matches!(ch, '(' | ')' | '_' | '.' | ','));
            let literal = |text: &str| {
                text.split(['(', ')', ',']).all(|part| {
                    part.is_empty()
                        || (part.chars().next().is_some_and(|ch| ch.is_ascii_digit())
                            && part.chars().all(|ch| ch.is_ascii_digit() || ch == '_'))
                })
            };
            // The removed payload must be integer literals in either case:
            // an expression there (`Code(8 / amount)`) may panic before the
            // old exit returns, and then even a wildcard pin fails on both.
            literal(removed) && (wildcard || pinned == removed)
        }
        _ => false,
    }
}

/// #18663: whether the test's body is exactly one assertion statement and
/// nothing else. Any other statement may fail on the old owner too (a second
/// assertion, a `panic!`, an `unwrap()`, a helper call, an overflow), and
/// then the pin beside it does not discriminate. Only an optional plain `fn`
/// header may precede the assertion and only `;` and the closing brace may
/// follow it; everything else is no credit.
fn test_holds_one_assertion(test: &TestSummary) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    // The body text may start at the `fn` token; a test named
    // `assert_zero_is_rejected` is not a second assertion.
    let body_start = masked
        .find('{')
        .filter(|at| {
            masked
                .get(..*at)
                .is_some_and(|header| header.contains("fn "))
        })
        .map_or(0, |at| at + 1);
    let Some(body) = masked.get(body_start..) else {
        return false;
    };
    if body.matches("assert").count() != 1 {
        return false;
    }
    let Some(at) = body.find("assert").map(|at| at + body_start) else {
        return false;
    };
    let (Some(head), Some(rest)) = (masked.get(..at), masked.get(at + "assert".len()..)) else {
        return false;
    };
    let head = head.trim();
    let plain_header = head.is_empty()
        || (head.ends_with('{')
            && head.matches('{').count() == 1
            && !head.contains([';', '}'])
            && !head.contains("should_panic")
            && (head == "{" || head.contains("fn ")));
    if !plain_header {
        return false;
    }
    let Some(open) = rest.find('(') else {
        return false;
    };
    // Only the two std macros: any other `assert..!` name (`assert_matches!`,
    // a helper macro) may be defined by the test file or the crate.
    let name_is_macro = rest
        .get(..open)
        .is_some_and(|name| matches!(name, "!" | "_eq!"));
    if !name_is_macro {
        return false;
    }
    let mut depth = 0usize;
    for (index, ch) in rest.char_indices().skip_while(|(index, _)| *index < open) {
        match ch {
            '(' => depth += 1,
            ')' => {
                let Some(left) = depth.checked_sub(1) else {
                    return false;
                };
                depth = left;
                if depth == 0 {
                    let tail = rest.get(index + 1..).unwrap_or("x");
                    return tail.matches('}').count() <= 1
                        && tail
                            .chars()
                            .all(|ch| ch.is_whitespace() || matches!(ch, ';' | '}'));
                }
            }
            _ => {}
        }
    }
    false
}

/// #18663: whether a test also holds an inequality or negation naming the
/// removed variant (`assert_ne!(.., Err(E::Other))`, `!matches!(.., E::Other)`).
/// Such a test contradicts or muddies the pin, so it earns no credit.
fn test_negates_variant(test: &TestSummary, qualifier: &str, variant: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    masked.split(';').any(|statement| {
        (statement.contains("assert_ne!")
            || statement.contains("!matches!")
            || statement.contains("assert!(!")
            || statement.contains("assert!( !"))
            && spells_variant_path(statement, qualifier, variant)
    })
}

/// The whole-assertion operands of an exact error-variant pin: the one that
/// is exactly a bare `owner(..)` call, optionally followed by `.unwrap_err()`,
/// and the one it is compared with. `assert_eq!(owner(..), expected)`, either
/// order, or `assert!(matches!(owner(..), expected))`. A call that is only a
/// piece of a larger expression (`owner(..).or(other)`, `wrap(owner(..))`)
/// can hide a value the owner did not produce, so it is not read (#18663).
fn owner_result_operands<'t>(masked: &'t str, owner: &str) -> Option<(&'t str, &'t str)> {
    let open = masked.find('(')?;
    let name = masked.get(..open)?.trim();
    let inner = masked.get(open + 1..)?.trim_end().strip_suffix(')')?;
    // `matches!(value, pattern)` has the value first only.
    let (operands, value_first) = match name {
        "assert_eq!" | "debug_assert_eq!" => (split_top_level_commas(inner), false),
        "assert!" | "debug_assert!" => {
            let matches = inner.trim().strip_prefix("matches!(")?;
            (
                split_top_level_commas(matches.trim_end().strip_suffix(')')?),
                true,
            )
        }
        "assert_matches!" | "debug_assert_matches!" => (split_top_level_commas(inner), true),
        _ => return None,
    };
    let [first, second] = operands.as_slice() else {
        return None;
    };
    let is_value = |operand: &str| {
        let operand = operand.trim();
        let operand = operand.strip_suffix(".unwrap_err()").unwrap_or(operand);
        let Some(rest) = operand.strip_prefix(owner) else {
            return false;
        };
        let rest = rest.trim_start();
        rest.starts_with('(')
            && rest.ends_with(')')
            && matching_close(rest, 0) == Some(rest.len() - 1)
    };
    if value_first {
        return (is_value(first) && !is_value(second)).then_some((first.trim(), second.trim()));
    }
    if is_value(first) && !is_value(second) {
        Some((first.trim(), second.trim()))
    } else if is_value(second) && !is_value(first) {
        Some((second.trim(), first.trim()))
    } else {
        None
    }
}

/// The offset of the `)` matching the `(` at `open`.
fn matching_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'(' => depth += 1,
            b')' => {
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

/// Whether a probe token other than the changed error's enum qualifier
/// appears in `text` as a whole word (#18691). The qualifier alone names the
/// type, not the changed variant or value, and the token extractor keeps it
/// only for names longer than two characters.
fn token_match_beyond_qualifier(probe_tokens: &[String], text: &str, qualifier: &str) -> bool {
    probe_tokens
        .iter()
        .filter(|token| token.as_str() != qualifier)
        .any(|token| contains_as_whole_word(text, token))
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

/// Whether the operand reads the result of a qualified call of an impl-method
/// owner: `Type::owner(..)` or `Type::owner(..).method(..)`.
///
/// A trait impl method is the only owner a test can call through a type path,
/// so the qualifier names the owner and the value read through the call (or
/// through a method on its result) is the owner's own.
fn operand_reads_impl_owner_call(operand: &str, owner: &str, impl_type: &str) -> bool {
    let operand = operand.trim();
    if super::owner_pin::is_whole_impl_owner_call(operand, owner, impl_type) {
        return true;
    }
    // #14206: a method on the owner's result carries the owner's value.
    let Some(dot) = first_top_level_dot(operand) else {
        return false;
    };
    let base = operand[..dot].trim();
    let rest = operand[dot..].trim_start();
    rest.starts_with('.') && super::owner_pin::is_whole_impl_owner_call(base, owner, impl_type)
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
/// binding after the assertion also refuses the sibling exclusion. Closure
/// parameters and `for`/`match` binders are not read here.
pub(in crate::analysis) fn test_body_shadows_owner(test: &TestSummary, owner: &str) -> bool {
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
    /// #20083: the values of the float literals in the changed expression.
    /// A digit-run token found inside a float literal of the assertion
    /// confirms only when that literal is one of these values.
    changed_floats: &'a [f64],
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
    /// #20124: see [`ReturnOracleAdmission::arm_float_change`].
    arm_float_change: Option<ArmFloatAdmission<'a>>,
    /// #20124: this assertion is an exact pin of the bare owner call, which
    /// the test neither shadows nor imports from elsewhere, under the
    /// standard assertion macros, against a float equal to neither arm
    /// literal. Set per assertion.
    arm_float_blind: bool,
    /// Probe tokens that name a binding only the owner holds (a parameter
    /// or `let` local) on a value probe. They confirm observation only in
    /// an assertion that calls the owner; anywhere else the shared name is
    /// coincidence (#5830).
    owner_scoped_tokens: &'a [String],
    /// #18046: numeric literals that are one operand of a changed
    /// arithmetic value (`100` in `100 - dist(a, b) * 100 / len`). An
    /// owner-bound pin whose expected value equals such an operand names
    /// that number, not this expression's result (the call may take another
    /// return), so these confirm only as an input passed to the owner call
    /// (`assert_eq!(tax(100), 8)` for `amount * 8 / 100`, #5830), never
    /// outside it. A literal-only expression's folded value (`8 * 100` ->
    /// `800`) is not here.
    operand_literal_tokens: &'a [String],
    /// Whether the current test's body defines or binds a local under the
    /// owner's bare name, so a bare call to it may not reach the owner
    /// (RIPR-SPEC-0231 sibling exclusion).
    owner_shadowed: bool,
    /// #18943: the current test is related to the owner only by proximity
    /// (same file or module) while another related test reaches the owner by
    /// a call. A shared constant name (`MIB`, an upper-case token) in such a
    /// test's assertion names an item the owner merely uses; the assertion
    /// never observes the owner's result, so the token does not confirm a
    /// value probe. Other shared tokens and owner-call pins keep their gates.
    proximity_token_withheld: bool,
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
    /// #18663: `(qualifier, variant)` of the error variant a one-line swap at
    /// this exit removed, when the owner can no longer produce it.
    removed_variant_exit: Option<(&'a str, &'a str)>,
    /// #18663: the payload the removed exit built for that variant
    /// (`(8)` of `Code(8)`, whitespace removed), `None` for a unit variant.
    removed_variant_exit_payload: Option<&'a str>,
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

#[cfg(any(test, kani))]
mod cap_contract;

mod bound_wrapped_operand;
mod helper_literal_argument;
mod twin_resolve;
mod use_tree;

mod owner_selected_expected;

#[cfg(kani)]
mod kani_proofs;

mod tuple_operand_read;

/// A changed `unwrap_or` default the asserted value shows was not taken.
mod untaken_default;

/// `use enc::f;` beside `mod enc;` in a library file.
mod sibling_module_import;

mod owner_independent_operands;

mod result_side_owner;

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
    self_copy_compared_place(assertion).is_some()
}

/// The stable place both operands of a copy self-comparison read, when
/// [`compares_value_with_its_own_copy`] would admit the assertion.
pub(in crate::analysis::classify) fn self_copy_compared_place(assertion: &str) -> Option<String> {
    fn place(operand: &str) -> Option<String> {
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
    let [left, right] = equality_operands(&with_parenthesized_equality_macro(assertion))?;
    place(&left).filter(|left| place(&right).as_ref() == Some(left))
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
            && (terms_outside_owner_calls(&actual, owner)
                == terms_outside_owner_calls(&value, owner)
                // #17876: a branch that yields the owner's result is the
                // owner's value on that path, whatever chooses it.
                || owner_selected_expected::selects_owner_value_on_a_branch(
                    &value, owner, free_owner,
                ))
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

/// #17876: an equality whose one side calls the owner and whose other side
/// is a name the single-binding reader cannot read (an rstest `#[case]`
/// parameter or an earlier `let` that the body rebinds), when one of the
/// name's bindings in `test_body` takes its value from an owner call. That
/// binding may be the one the assertion sees, so the sides can move
/// together.
fn expected_operand_rebound_from_owner(
    text: &str,
    test_body: &str,
    owner: &str,
    free_owner: bool,
    operand_value: &dyn Fn(&str) -> Option<String>,
) -> bool {
    let Some([left, right]) = equality_operands(text) else {
        return false;
    };
    let calls = |operand: &str| calls_owner(operand, owner, free_owner);
    let expected = match (calls(&left), calls(&right)) {
        (true, false) => right,
        (false, true) => left,
        _ => return false,
    };
    operand_value(&expected).is_none()
        && owner_selected_expected::unread_name_bound_from_owner(
            test_body, &expected, owner, free_owner,
        )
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
                // #17876: one side is a bare owner call and the other yields
                // an owner call from a branch.
                || [(left, right), (right, left)].iter().any(|(bare, other)| {
                    terms_outside_owner_calls(bare, owner).is_empty()
                        && owner_selected_expected::selects_owner_value_on_a_branch(
                            other, owner, free_owner,
                        )
                })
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
    // Every string spelling has an opening double quote, even if unterminated.
    if !text.contains('"') {
        return Vec::new();
    }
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
            // #19097: a turbofish's generic list (`Ok::<_, ()>(..)`) is one
            // group, so its comma does not split the argument. Inside it,
            // every `<` opens a nested list (`::<Vec<u8>, ()>`) and `->`
            // is a return arrow, not a closer.
            '<' if stack.last() == Some(&'<') || text[..index].trim_end().ends_with("::") => {
                stack.push('<');
            }
            '>' if stack.last() == Some(&'<') && !text[..index].ends_with('-') => {
                stack.pop();
            }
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

/// #18046: whether a changed value expression computes with a binary
/// arithmetic operator and is not a comparison (`x > 101`, `n == 0`), whose
/// literals are boundary inputs rather than operands of a computed value.
/// A continuation line of a multi-line expression (`* 100 / len`) counts
/// through its leading operator. Operators are read with rustfmt spacing, and
/// comments and string contents are masked first.
fn is_arithmetic_value(expression: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(expression);
    let padded = format!(" {} ", masked.trim());
    let arithmetic = [" + ", " - ", " * ", " / ", " % "]
        .iter()
        .any(|operator| padded.contains(operator));
    let relational = [" > ", " < ", " >= ", " <= ", " == ", " != "]
        .iter()
        .any(|operator| padded.contains(operator));
    arithmetic && !relational
}

/// #18046: the tokens that spell the value a changed arithmetic expression
/// evaluates to: the folded value of a literal-only integer expression
/// (`8 * 100` -> `800`, #10479; also after `return ` or as a field
/// initializer `total: 8 * 100,`), and nothing otherwise. A digit token of
/// the expression outside this set is an operand, not the result.
fn literal_value_tokens(expression: &str) -> Vec<String> {
    let mut text = expression.trim();
    text = text.strip_prefix("return ").unwrap_or(text).trim();
    text = text.trim_end_matches([',', ';']).trim();
    // A field initializer `name: value` (not a `::` path).
    if let Some((head, rest)) = text.split_once(':')
        && !rest.starts_with(':')
        && !head.trim().is_empty()
        && head
            .trim()
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        text = rest.trim();
    }
    super::value_transfer::fold_literal_integer(text)
        .map(|folded| extract_identifier_tokens(&folded))
        .unwrap_or_default()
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
        changed_floats,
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
        arm_float_change: _,
        arm_float_blind,
        owner_scoped_tokens,
        operand_literal_tokens,
        owner_shadowed,
        proximity_token_withheld,
        sibling_excluded,
        owner_pin_required,
        removed_variant_arm: _,
        removed_variant_exit: _,
        removed_variant_exit_payload: _,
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
    let assertion_floats = std::cell::OnceCell::new();
    let token_match = probe_tokens
        .iter()
        .any(|token| names_token(&assertion.text, token, &assertion_floats, changed_floats));
    // #5830: the subset of `token_match` that can confirm observation. An
    // owner-scoped token counts only when the assertion is bound to the
    // owner's result: it calls the owner, or names a test `let` bound from
    // an owner call (`let value = score(1); assert!(matches!(value, 2))`).
    // Scope this lexical token confirmation to return assertion operands,
    // not diagnostics. Keep full text for association and rendering.
    let return_operands = matches!(family, ProbeFamily::ReturnValue)
        .then(|| return_confirmation_operands(&assertion.text))
        .flatten();
    let confirmation_text = return_operands.as_deref().unwrap_or(&assertion.text);
    let confirmation_floats = std::cell::OnceCell::new();
    let confirming_token_match = confirmation_tokens
        .unwrap_or(probe_tokens)
        .iter()
        .any(|token| {
            probe_tokens.contains(token)
                && !(proximity_token_withheld && super::argument_fold::is_const_like(token))
                && names_token(
                    confirmation_text,
                    token,
                    &confirmation_floats,
                    changed_floats,
                )
                && (owner_bound || !owner_scoped_tokens.contains(token))
                && (!operand_literal_tokens.contains(token)
                    || owner_callee.is_some_and(|owner| {
                        !terms_outside_owner_calls(confirmation_text, owner).contains(token)
                    }))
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
    let has_token_match = if matches!(family, ProbeFamily::MatchArm) && arm_float_blind {
        // #20124: the pin fails on both versions when the call takes the
        // changed arm and passes on both when it takes another, so neither
        // a selection nor a token of this assertion observes the arm.
        false
    } else if arm_result_remapped && matches!(family, ProbeFamily::MatchArm) {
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
        // #18691: the enum qualifier this assertion shares with the changed
        // line is not an observation of it for any family. Counting it gave
        // a long type name (`PayError`) a match that a short one (`E`, which
        // the token extractor drops) never got, so the reading depended on
        // the enum's name.
        let beyond_qualifier =
            token_match_beyond_qualifier(probe_tokens, &assertion.text, qualifier);
        return (beyond_qualifier || effect_literal_match, false);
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
        // #18663: the same holds for the variant a one-line swap at this
        // exit removed.
        let variant_matches =
            contains_as_whole_word(&assertion.text, variant) || removed_variant_selected;
        let variant_confirms = variant_matches && required_pin_observed;
        if matches!(family, ProbeFamily::ErrorPath) {
            return (variant_matches, variant_confirms);
        }
        // #20036: a removed-variant pin at a swapped exit names no token of
        // the new construction, so it matches the same line's `return_value`
        // probe only through the selection the `error_path` probe reads.
        let removed_exit_pin =
            removed_variant_selected && matches!(family, ProbeFamily::ReturnValue);
        // #18691: an exact pin of a sibling variant shares only the enum
        // qualifier with the changed line, which observes nothing whatever
        // the enum is named (see the sibling branch above).
        let observed_by_token = match error_construction_qualifier {
            Some(qualifier)
                if !variant_matches
                    && names_only_sibling_variants(&assertion.text, qualifier, variant) =>
            {
                token_match_beyond_qualifier(probe_tokens, &assertion.text, qualifier)
            }
            _ => token_match,
        };
        return (
            observed_by_token || effect_literal_match || removed_exit_pin,
            variant_confirms,
        );
    }
    let family_match = oracle_matches_family(family, assertion);
    // #21130: a result-side check of a bare owner call observes the side a
    // changed guard predicate decides (RIPR-SPEC-0227), at the weak
    // strength its kind carries, whatever the literal and however many
    // other assertions the test holds.
    let owner_result_side = matches!(family, ProbeFamily::Predicate)
        && matches!(
            assertion.kind,
            OracleKind::BroadError | OracleKind::SmokeOnly
        )
        && !import_defeats_owner
        && !cross_package_defeats_owner
        && !owner_shadowed
        && owner_callee.is_some_and(|owner| {
            result_side_owner::observes_owner_result_side(&assertion.text, owner)
        });
    let matched = token_match
        || effect_literal_match
        || family_match
        || owner_result_side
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
            changed_floats: &[],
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
            arm_float_change: None,
            arm_float_blind: false,
            owner_scoped_tokens: &[],
            operand_literal_tokens: &[],
            owner_shadowed: false,
            proximity_token_withheld: false,
            sibling_excluded: false,
            owner_pin_required: false,
            removed_variant_arm: None,
            removed_variant_exit: None,
            removed_variant_exit_payload: None,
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
/// Every `use` statement in `source` with the byte offset of its `use` keyword.
pub(super) fn use_statement_spans(source: &str) -> Vec<(usize, String)> {
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let use_starts = bytes[index] == b'u'
            && bytes.get(index + 1) == Some(&b's')
            && bytes.get(index + 2) == Some(&b'e')
            && (index == 0 || !is_ident_byte(bytes[index - 1]))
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
                let statement = masked[index..=end].to_string();
                let trimmed = statement
                    .trim()
                    .strip_suffix(';')
                    .unwrap_or(statement.trim())
                    .trim_end()
                    .to_string();
                out.push((index, trimmed));
                index = end + 1;
                continue;
            }
        }
        index += 1;
    }
    out
}

pub(in crate::analysis) fn file_use_statements(source: &str) -> Vec<String> {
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

pub(super) fn flatten_use_items(prefix: &str, items: &str, out: &mut Vec<UsePath>) {
    // #20789: an explicit stack, so a deeply nested tree cannot overflow.
    use_tree::walk_use_items(prefix, items, |prefix, item| {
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
        false
    });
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
    use_statements_import_foreign_callee_name_in_test_file(
        statements,
        callee,
        crate_names,
        false,
        &std::collections::BTreeSet::new(),
        &std::collections::BTreeSet::new(),
        &std::collections::BTreeSet::new(),
    )
}

/// Like [`use_statements_import_foreign_callee_name`], but when
/// `integration_test_file` is true a leading `crate::`, `self::`, or `super::`
/// names the test crate, not the owner's library. `local_module_names` holds
/// modules declared in that file; `inline_local_module_names` is the inline
/// subset for bare `use common::item;` paths (#19892).
/// `library_reexport_inline_modules` names inline modules that `pub use` the
/// callee from a workspace package without defining their own item (#19892).
pub(in crate::analysis) fn use_statements_import_foreign_callee_name_in_test_file(
    statements: &[String],
    callee: &str,
    crate_names: &std::collections::BTreeSet<String>,
    integration_test_file: bool,
    local_module_names: &std::collections::BTreeSet<String>,
    inline_local_module_names: &std::collections::BTreeSet<String>,
    library_reexport_inline_modules: &std::collections::BTreeSet<String>,
) -> bool {
    if callee.is_empty() {
        return false;
    }
    for statement in statements {
        let statement = statement.as_str();
        if !use_statement_binds_name(statement, callee) {
            continue;
        }
        if use_statement_import_of_callee_is_foreign(
            statement,
            callee,
            crate_names,
            integration_test_file,
            local_module_names,
            inline_local_module_names,
            library_reexport_inline_modules,
        ) {
            return true;
        }
    }
    false
}

fn segment_names_workspace_package(
    segment: &str,
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    crate_names
        .iter()
        .any(|name| name == segment || crate_identifier(name) == segment)
}

fn segment_names_owner_crate_in_unit_tests(segment: &str) -> bool {
    segment == "crate" || segment == "self" || segment == "super"
}

fn use_path_binds_callee(path: &UsePath, callee: &str) -> bool {
    if path.alias.as_deref() == Some(callee) {
        return true;
    }
    let terminal = path.path.rsplit("::").next().unwrap_or(&path.path);
    terminal == callee && terminal != "*" && terminal != "self"
}

fn use_statement_paths_binding_callee(statement: &str, callee: &str) -> Vec<String> {
    let Some(rest) = statement.trim_start().strip_prefix("use") else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    flatten_use_items("", rest.trim(), &mut paths);
    paths
        .into_iter()
        .filter(|path| use_path_binds_callee(path, callee))
        .map(|path| path.path)
        .collect()
}

fn use_statement_import_of_callee_is_foreign(
    statement: &str,
    callee: &str,
    crate_names: &std::collections::BTreeSet<String>,
    integration_test_file: bool,
    local_module_names: &std::collections::BTreeSet<String>,
    inline_local_module_names: &std::collections::BTreeSet<String>,
    library_reexport_inline_modules: &std::collections::BTreeSet<String>,
) -> bool {
    for path in use_statement_paths_binding_callee(statement, callee) {
        let segments: Vec<&str> = path
            .split("::")
            .filter(|segment| !segment.is_empty() && *segment != "*")
            .collect();
        let Some(first_segment) = segments.first().copied() else {
            continue;
        };
        if !integration_test_file {
            let own = segment_names_owner_crate_in_unit_tests(first_segment)
                || segment_names_workspace_package(first_segment, crate_names);
            if !own {
                return true;
            }
            continue;
        }
        if segment_names_workspace_package(first_segment, crate_names) {
            continue;
        }
        if segment_names_owner_crate_in_unit_tests(first_segment) {
            let rest = &segments[1..];
            if let Some(&module) = rest.first()
                && local_module_names.contains(module)
            {
                if library_reexport_inline_modules.contains(module) {
                    continue;
                }
                if inline_local_module_names.contains(module) {
                    return true;
                }
                // Out-of-line module: same as bare `use module::callee` (#14466).
                continue;
            }
            if rest == [callee] {
                return true;
            }
            if rest
                .first()
                .is_some_and(|module| segment_names_workspace_package(module, crate_names))
            {
                continue;
            }
            return true;
        }
        if inline_local_module_names.contains(first_segment) {
            if library_reexport_inline_modules.contains(first_segment) {
                continue;
            }
            return true;
        }
        if local_module_names.contains(first_segment) {
            continue;
        }
        if !segment_names_workspace_package(first_segment, crate_names) {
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
    file_imports_foreign_callee_name_in_test_file(
        source,
        callee,
        crate_names,
        false,
        &std::collections::BTreeSet::new(),
        &std::collections::BTreeSet::new(),
        &std::collections::BTreeSet::new(),
    )
}

/// [`file_imports_foreign_callee_name`] for the text of the indexed `file`,
/// where `use enc::f;` beside `mod enc;` is this crate's own path (#21161).
pub(in crate::analysis) fn indexed_file_imports_foreign_callee_name(
    file: &std::path::Path,
    source: &str,
    callee: &str,
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    use_statements_import_foreign_callee_name(
        &sibling_module_import::use_statements_of(file, source),
        callee,
        crate_names,
    ) || super::macro_item_names::macro_may_define_item_named(source, callee)
}

/// [`file_imports_foreign_callee_name`] with integration-test-file context
/// (#19892).
pub(in crate::analysis) fn file_imports_foreign_callee_name_in_test_file(
    source: &str,
    callee: &str,
    crate_names: &std::collections::BTreeSet<String>,
    integration_test_file: bool,
    local_module_names: &std::collections::BTreeSet<String>,
    inline_local_module_names: &std::collections::BTreeSet<String>,
    library_reexport_inline_modules: &std::collections::BTreeSet<String>,
) -> bool {
    use_statements_import_foreign_callee_name_in_test_file(
        &file_use_statements(source),
        callee,
        crate_names,
        integration_test_file,
        local_module_names,
        inline_local_module_names,
        library_reexport_inline_modules,
    ) // #7985: a macro that may define an item of the name rebinds it as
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
/// A file, a name, and the invocation start of a generated owner of that
/// name, which does not count as a rival definer (#9478).
type MacroDefinedKey = (std::path::PathBuf, String, Option<u32>);
type GeneratedOwnerInvocationKey = (std::path::PathBuf, String, usize);

#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct FileUseStatements {
    by_file: crate::analysis::sync_memo::SyncMemo<
        std::collections::BTreeMap<std::path::PathBuf, Vec<String>>,
    >,
    /// #7985: per file and name, whether a macro invocation may define an
    /// item of that name.
    macro_defined:
        crate::analysis::sync_memo::SyncMemo<std::collections::BTreeMap<MacroDefinedKey, bool>>,
    /// Each file's macro sites, parsed once however many names ask.
    macro_sites: crate::analysis::sync_memo::SyncMemo<
        std::collections::BTreeMap<
            std::path::PathBuf,
            std::sync::Arc<super::macro_item_names::MacroSites>,
        >,
    >,
    /// Per (file, name, line): start of the owner-macro invocation (#9478).
    generated_owner_invocations: crate::analysis::sync_memo::SyncMemo<
        std::collections::BTreeMap<GeneratedOwnerInvocationKey, Option<u32>>,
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
        own_invocation: Option<u32>,
    ) -> bool {
        let file = file.to_path_buf();
        let key = (file.clone(), callee.to_string(), own_invocation);
        if let Some(known) = self.macro_defined.borrow().get(&key) {
            return *known;
        }
        // Build the scan outside the memo lock: a full-file parse behind the
        // guard would serialize workers that first query different files.
        let sites = self
            .macro_sites
            .get_or_build(&file, || super::macro_item_names::MacroSites::scan(source));
        let defined = sites.may_define_beside(callee, own_invocation);
        self.macro_defined.borrow_mut().insert(key, defined);
        defined
    }

    /// Memoized [`generated_owner_invocation_start`] for one generated owner.
    pub(in crate::analysis) fn generated_owner_invocation(
        &self,
        file: &std::path::Path,
        source: &str,
        name: &str,
        line: usize,
    ) -> Option<u32> {
        let file = file.to_path_buf();
        let key = (file.clone(), name.to_string(), line);
        if let Some(known) = self.generated_owner_invocations.borrow().get(&key) {
            return *known;
        }
        let start = crate::analysis::syntax::generated_owner_invocation_start(source, line, name);
        self.generated_owner_invocations
            .borrow_mut()
            .insert(key, start);
        start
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
        let statements = sibling_module_import::use_statements_of(file, source);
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
pub(in crate::analysis::classify) fn all_use_statements(masked: &str) -> Vec<String> {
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
pub(in crate::analysis) fn use_statement_binds_name(statement: &str, callee: &str) -> bool {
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
    // #20789: an explicit stack, so a deeply nested tree cannot overflow.
    use_tree::walk_use_items("", items, |_, item| {
        braceless_item_binds(item, callee, mode)
    })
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

/// The float literals of a text, in text order: span and value.
type FloatLiterals = Vec<(std::ops::Range<usize>, Option<f64>)>;

/// The float literals in `text` (`100.25`, `1_000.5`, `2.5f32`, `1.0e-3`):
/// each one's byte range and its value when the spelling parses. A field or
/// tuple access (`pair.0`, `x.len`) and a range (`1..100`) are not literals:
/// digits that start a token, a point, then a digit.
fn float_literals(text: &str) -> FloatLiterals {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&(start, ch)) = chars.get(at) {
        let previous = at
            .checked_sub(1)
            .and_then(|before| chars.get(before))
            .map(|(_, ch)| *ch);
        // A `.` before a digit is a field access (`x.0`) unless it closes a
        // range operator (`..100.25`), whose end is a literal of its own.
        let range_end = at
            .checked_sub(2)
            .and_then(|before| chars.get(before))
            .is_some_and(|(_, ch)| *ch == '.');
        let starts_token =
            previous.is_none_or(|before| !(word(before) || (before == '.' && !range_end)));
        if !(starts_token && ch.is_ascii_digit()) {
            at += 1;
            continue;
        }
        let run = |from: usize, keep: &dyn Fn(char) -> bool| {
            chars
                .iter()
                .skip(from)
                .take_while(|(_, ch)| keep(*ch))
                .count()
        };
        let point = at + run(at, &|ch| ch.is_ascii_digit() || ch == '_');
        let is_point = chars.get(point).is_some_and(|(_, ch)| *ch == '.');
        let fraction_led = chars
            .get(point + 1)
            .is_some_and(|(_, ch)| ch.is_ascii_digit());
        if !(is_point && fraction_led) {
            at = point.max(at + 1);
            continue;
        }
        let mut end = point + 1 + run(point + 1, &word);
        // A signed exponent: `1.0e-3`.
        let exponent_open = chars
            .get(end.saturating_sub(1))
            .is_some_and(|(_, ch)| matches!(ch, 'e' | 'E'));
        let signed = chars
            .get(end)
            .is_some_and(|(_, ch)| matches!(ch, '+' | '-'));
        if exponent_open && signed {
            let digits = run(end + 1, &word);
            if digits > 0 {
                end += 1 + digits;
            }
        }
        // A dotted run (`192.168.1.10`, `1.2.3`) is not a float: its digit
        // words stay outside every float literal, as on main.
        let dotted = chars.get(end).is_some_and(|(_, ch)| *ch == '.')
            && chars
                .get(end + 1)
                .is_some_and(|(_, ch)| ch.is_ascii_digit());
        if dotted {
            at = end + run(end, &|ch| ch.is_ascii_digit() || ch == '.' || ch == '_');
            continue;
        }
        let stop = chars.get(end).map_or(text.len(), |(offset, _)| *offset);
        let spelled: String = text
            .get(start..stop)
            .unwrap_or("")
            .chars()
            .filter(|ch| *ch != '_')
            .collect();
        found.push((start..stop, float_prefix_value(&spelled)));
        at = end;
    }
    found
}

/// The value of the float a spelling starts with, whatever follows it: a
/// type suffix (`100.5f64`) or, inside a string, a unit (`100.5ms`). An
/// `f32` literal holds its value at `f32` precision: `16777216.5f32` is
/// `16777216.0`.
fn float_prefix_value(spelled: &str) -> Option<f64> {
    let (number, suffix) = float_prefix_split(spelled)?;
    if suffix.starts_with("f32") {
        return number.parse::<f32>().ok().map(f64::from);
    }
    number.parse::<f64>().ok()
}

/// The decimal number a float spelling starts with, read as `f64` whatever
/// its suffix: an `f32` owner pinned `100.1` is compared at `f32` by the
/// test, so a changed `100.1f32` also spells `100.1`.
fn float_decimal_value(spelled: &str) -> Option<f64> {
    float_prefix_split(spelled)?.0.parse::<f64>().ok()
}

/// A float spelling split into its number and whatever follows it.
fn float_prefix_split(spelled: &str) -> Option<(&str, &str)> {
    let digits = |text: &str| text.chars().take_while(char::is_ascii_digit).count();
    let whole = digits(spelled);
    let fraction = digits(spelled.get(whole + 1..)?);
    if whole == 0 || fraction == 0 {
        return None;
    }
    let mut end = whole + 1 + fraction;
    let tail = spelled.get(end..).unwrap_or("");
    if tail.starts_with(['e', 'E']) {
        let sign = usize::from(
            tail.get(1..)
                .is_some_and(|rest| rest.starts_with(['+', '-'])),
        );
        let exponent = digits(tail.get(1 + sign..).unwrap_or(""));
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    Some((spelled.get(..end)?, spelled.get(end..).unwrap_or("")))
}

/// The numbers a changed expression spells: its float literals, and its
/// integer literals as floats (`105 as f64` is pinned as `105.0`).
fn changed_number_values(text: &str) -> Vec<f64> {
    let literals = float_literals(text);
    let mut values: Vec<f64> = literals
        .iter()
        .filter_map(|(range, _)| {
            let spelled: String = text
                .get(range.clone())?
                .chars()
                .filter(|ch| *ch != '_')
                .collect();
            float_decimal_value(&spelled)
        })
        .collect();
    // An `f32` value read as `f64` (`100.1f32 as f64`) is pinned at its
    // widened value, `100.0999984741211`.
    let widened: Vec<f64> = values
        .iter()
        .map(|value| f64::from(*value as f32))
        .filter(|value| value.is_finite())
        .collect();
    values.extend(widened);
    // The text with its float literals taken out, in one pass.
    let mut rest = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, _) in &literals {
        rest.push_str(text.get(copied..range.start).unwrap_or(""));
        rest.push(' ');
        copied = range.end;
    }
    rest.push_str(text.get(copied..).unwrap_or(""));
    values.extend(extract_identifier_tokens(&rest).iter().filter_map(|token| {
        let digits: String = token
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '_')
            .filter(|ch| *ch != '_')
            .collect();
        digits.parse::<f64>().ok()
    }));
    values
}

/// The digit-led words of `text` that can name a digit run of the changed
/// expression (#20083). A word outside every float literal always can. A
/// word inside a float literal (`100` in `100.25`) is part of that literal's
/// value, and can only when the literal is one of `changed_floats` (sorted by
/// `f64::total_cmp`).
fn confirming_digit_words(
    text: &str,
    changed_floats: &[f64],
) -> std::collections::BTreeSet<String> {
    let literals = float_literals(text);
    let ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut words = std::collections::BTreeSet::new();
    let mut offset = 0;
    for piece in text.split(|ch: char| !ident(ch)) {
        let start = offset;
        let end = start + piece.len();
        offset = text
            .get(end..)
            .and_then(|rest| rest.chars().next())
            .map_or(end, |separator| end + separator.len_utf8());
        if !piece.starts_with(|ch: char| ch.is_ascii_digit()) {
            continue;
        }
        // The literals are in text order and do not overlap.
        let next = literals.partition_point(|(range, _)| range.end < end);
        let confirms = match literals
            .get(next)
            .filter(|(range, _)| range.start <= start && end <= range.end)
        {
            // A spelling with no readable value is matched as text.
            Some((_, value)) => value.is_none_or(|value| {
                changed_floats
                    .binary_search_by(|changed| changed.total_cmp(&value))
                    .is_ok()
            }),
            None => true,
        };
        if confirms {
            words.insert(piece.to_string());
        }
    }
    words
}

/// Whether `text` names `token` as a whole word. A token that starts with a
/// digit is a digit run of the changed expression and is looked up in
/// `digit_words`, the [`confirming_digit_words`] of `text`, read once per
/// text and only when such a token is present.
fn names_token(
    text: &str,
    token: &str,
    digit_words: &std::cell::OnceCell<std::collections::BTreeSet<String>>,
    changed_floats: &[f64],
) -> bool {
    let digit_run = token.starts_with(|ch: char| ch.is_ascii_digit())
        && token
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if !digit_run {
        return contains_as_whole_word(text, token);
    }
    digit_words
        .get_or_init(|| confirming_digit_words(text, changed_floats))
        .contains(token)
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

/// The operands of a top-level assertion macro, the text a return-value
/// token must appear in to confirm observation (not a diagnostic argument).
/// The macro may be written bare or through the standard-library path
/// (`std::assert_eq!`, `core::assert_eq!`, `::std::assert_eq!`) and with any
/// delimiter (`assert_eq![..]`, `assert_eq!{..}`, #19539). `None` for any
/// other statement shape, including a macro under another path, whose
/// operands this reading cannot tell from its diagnostic.
fn return_confirmation_operands(assertion_text: &str) -> Option<String> {
    const MACROS: &[&str] = &[
        "assert",
        "assert_eq",
        "assert_ne",
        "debug_assert",
        "debug_assert_eq",
        "debug_assert_ne",
        "assert_matches",
        "debug_assert_matches",
        "ensure",
    ];
    let mut rest = assertion_text.trim_start();
    rest = rest.strip_prefix("::").unwrap_or(rest);
    for root in ["std", "core"] {
        if let Some(tail) = rest
            .strip_prefix(root)
            .and_then(|tail| tail.trim_start().strip_prefix("::"))
        {
            rest = tail.trim_start();
            break;
        }
    }
    let name_end = rest
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .unwrap_or(rest.len());
    let (name, after) = rest.split_at(name_end);
    let delimited = after
        .strip_prefix('!')
        .is_some_and(|tail| tail.trim_start().starts_with(['(', '[', '{']));
    (MACROS.contains(&name) && delimited)
        .then(|| crate::analysis::extract::assertion_oracle_text(rest))
        .flatten()
}

/// #19151: whether an assertion's only tie to a return-value expression is a
/// crate-constant name. Repo mode reads this for a proximity-only test (one
/// that shares the owner's file, module or a token and is never seen calling
/// anything that reaches it), by the rule `ripr check` applies to the same
/// shape (#18943): a constant-like token (`MIB`) shared by the changed
/// expression and the assertion does not show the assertion observes the
/// owner's result. A constant counts wherever the statement names it
/// (operands, message or format arguments); a non-constant name counts only
/// in the compared operands, never the message (#19539). Another shared
/// operand token, other than the owner's own parameters and digit literals
/// (confirming only in an assertion bound to the owner, which a
/// proximity-only test is not), keeps the credit.
/// Known limit: unlike `ripr check`, a shared owner-local name or type name
/// also keeps the credit here, which leaves the earlier repo reading.
pub(in crate::analysis) fn assertion_shares_only_constant_names(
    expression: &str,
    assertion_text: &str,
    owner_parameters: &[String],
) -> bool {
    let operands = return_confirmation_operands(assertion_text);
    let operands = operands.as_deref().unwrap_or(assertion_text);
    // A constant named anywhere in the statement (operands, message or format
    // arguments) is the constant tie; a non-constant name confirms only from
    // the compared operands, never from the message (#19539).
    let mut constant_shared = false;
    // The generic extractor drops names of one or two characters, which are
    // noise for token matching. A short constant (`MB`, `KB`, `PI`) is the
    // tie this rule reads, so those join the names here.
    let short_constants = expression
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|word| (1..=2).contains(&word.len()) && super::argument_fold::is_const_like(word))
        .map(str::to_string);
    for token in crate::analysis::extract::extract_identifier_tokens(expression)
        .into_iter()
        .chain(short_constants)
    {
        if super::argument_fold::is_const_like(&token) {
            constant_shared |= contains_as_whole_word(assertion_text, &token);
        } else if contains_as_whole_word(operands, &token)
            && !owner_parameters.contains(&token)
            && !token.starts_with(|ch: char| ch.is_ascii_digit())
        {
            return false;
        }
    }
    constant_shared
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
    // #8387: when no related test has an established relation (every row is
    // linked only by file, module or name), a test the diff adds or changes
    // leads the whole list instead of only its own tier. Its own link is no
    // weaker evidence than a same-file or doctest neighbour, and the author
    // wrote it for this change. Ranking only: confidences, rows and credit
    // are unchanged, and a list with any reach-bearing row keeps today's order.
    let link_only = |test: &RelatedTest| {
        test.relation_reason
            .is_some_and(|reason| is_proximity_only(reason) || is_name_only_relation(reason))
    };
    let all_link_only = related.iter().all(link_only);
    let top_link_rank = if all_link_only {
        related.iter().map(related_test_rank).max().unwrap_or(0)
    } else {
        0
    };
    let effective_rank = |test: &RelatedTest| {
        if all_link_only && touched(test) {
            top_link_rank
        } else {
            related_test_rank(test)
        }
    };
    related.sort_by_cached_key(|test| {
        (
            std::cmp::Reverse(effective_rank(test)),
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

/// #15274: `[Enum::New, Enum::Old]` when the probe's changed expression and
/// its old text are each one whole `Enum::Variant` path (two plain
/// identifier segments, no `Self`, `self`, `super` or `crate` qualifier) of
/// the same `Enum` with different variants.
fn unit_variant_swap_paths(probe: &Probe) -> Option<[String; 2]> {
    use super::text::plain_enum_variant_path;
    let (new_enum, new_variant) =
        plain_enum_variant_path(probe.after.as_deref().unwrap_or(&probe.expression))?;
    let (old_enum, old_variant) = plain_enum_variant_path(probe.before.as_deref()?)?;
    (new_enum == old_enum && new_variant != old_variant).then(|| {
        [
            format!("{new_enum}::{new_variant}"),
            format!("{old_enum}::{old_variant}"),
        ]
    })
}

/// A relation made only by the test's name or path (a changed token, the
/// owner's name), with no captured call, helper chain or assertion affinity.
pub(super) fn is_name_only_relation(reason: RelationReason) -> bool {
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

/// The discriminate summary when retained related-test rows carry assertion
/// text but none is established as observing the change (#16609).
pub(in crate::analysis) const ASSERTIONS_NOT_OBSERVING_DISCRIMINATE_SUMMARY: &str =
    "Related tests contain assertions, but none is established as observing the changed behavior";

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
    (ProbeFamily::Predicate, OracleKind::WholeObjectEquality),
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
    (ProbeFamily::MatchArm, OracleKind::WholeObjectEquality),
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
mod exact_assertion_currentness_tests;
#[cfg(test)]
mod tests;

/// The argument of `Some(x)`, `Ok(x)` or `Err(x)` when `operand` is exactly
/// that single-argument prelude constructor and `body` neither defines nor
/// binds that name (a local `fn Some`, a `const`/`static`, or a `use .. as`).
fn prelude_wrapped_operand<'a>(operand: &'a str, body: &str) -> Option<&'a str> {
    let operand = operand.trim();
    let (name, rest) = ["Some", "Ok", "Err"]
        .into_iter()
        .find_map(|name| Some((name, operand.strip_prefix(name)?.strip_prefix('(')?)))?;
    let inner = rest.strip_suffix(')')?;
    let masked = crate::analysis::extract::mask_comments_and_strings(inner);
    let mut depth = 0i32;
    for ch in masked.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            ',' if depth == 0 => return None,
            _ => {}
        }
    }
    let masked_body = crate::analysis::extract::mask_comments_and_strings(body);
    let rebinds = [
        format!("fn {name}"),
        format!("const {name}"),
        format!("static {name}"),
        format!("as {name}"),
        format!("let {name}"),
        format!("struct {name}"),
        format!("enum {name}"),
    ]
    .iter()
    .any(|pattern| contains_as_whole_word(&masked_body, pattern));
    (depth == 0 && !rebinds).then_some(inner.trim())
}

/// The other side of `x && true`, `true && x`, `x || false` or `false || x`,
/// when the operand is exactly one top-level boolean operator with an identity
/// literal on one side. Such an operand compares equal to `x` for every `x`.
fn identity_literal_conjunct(operand: &str) -> Option<&str> {
    let operand = operand.trim();
    let masked = crate::analysis::extract::mask_comments_and_strings(operand);
    let mut depth = 0i32;
    let mut split = None;
    let bytes = masked.as_bytes();
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'&' | b'|' if depth == 0 && bytes.get(index + 1) == Some(&byte) => {
                if split.is_some() {
                    return None;
                }
                split = Some((index, byte));
                index += 1;
            }
            _ => {}
        }
        index += 1;
    }
    let (at, op) = split?;
    let (left, right) = (operand.get(..at)?.trim(), operand.get(at + 2..)?.trim());
    let identity = if op == b'&' { "true" } else { "false" };
    if right == identity && !left.is_empty() {
        Some(left)
    } else if left == identity && !right.is_empty() {
        Some(right)
    } else {
        None
    }
}
