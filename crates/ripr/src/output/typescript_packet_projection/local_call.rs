//! The call behind an asserted local (#22152, #22166).
//!
//! `const r = area(2, 3); expect(r).toBe(1);` observes only `r`, and a shape
//! that repeats `expect(r)` is the assertion the test already makes. The
//! analyzer states the call in `typescript_oracle_local_call`, so its input is
//! judged against the missing check as if the assertion held the call itself.

use super::{
    ObservedOwnerValue, TargetAssertionShape, TypeScriptBoundaryInputFact,
    TypeScriptBoundaryParametersFact, argument_equals_none, call_callee_is_owner, evidence_value,
    observed_owner_value, parse_static_call_expression, single_evidence_value,
    split_static_comparison, typescript_boundary_keyword_fact,
    typescript_target_assertion_shape_with_boundary_facts, value_preserving_core,
};
use crate::domain::Finding;

/// What the target shape of one finding is judged by.
pub(super) struct BoundaryFacts<'a> {
    pub(super) finding: &'a Finding,
    pub(super) discriminator: &'a str,
    pub(super) input: Option<&'a TypeScriptBoundaryInputFact>,
    pub(super) parameters: Option<&'a TypeScriptBoundaryParametersFact>,
}

/// The shape for an assertion on a plain local, whose own reading `shape` is
/// `expect(local)`. It stands only when the call behind the local is known and
/// is not shown to miss the missing check. `callable` is the name the packet's
/// test may call; a derived call of any other name is only a placeholder.
pub(super) fn judge_local_call(
    facts: &BoundaryFacts<'_>,
    shape: TargetAssertionShape,
    callable: Option<&str>,
    owner: Option<&str>,
) -> TargetAssertionShape {
    let discriminator = facts.discriminator;
    if !matches!(shape, TargetAssertionShape::Observed { .. })
        || split_static_comparison(discriminator).is_none()
    {
        return shape;
    }
    let placeholder = |callee: &str| {
        format!("expect({callee}(/* boundary input for {discriminator} */)).toBe(expected)")
    };
    let stated = single_evidence_value(facts.finding, "typescript_oracle_local_call: ");
    let Some(stated) = stated else {
        let owner = owner.unwrap_or("owner");
        return TargetAssertionShape::NotWholeOwnerCall {
            shape: placeholder(owner),
            owner: owner.to_string(),
        };
    };
    let (wait, call) = match stated.strip_prefix("await ") {
        Some(call) => ("await ", call),
        None => ("", stated),
    };
    let callee = call.split('(').next().unwrap_or(call);
    let judged = typescript_target_assertion_shape_with_boundary_facts(
        &facts.finding.probe.family,
        call,
        Some(discriminator),
        Some(callee),
        facts.input,
        facts.parameters,
        None,
    );
    let judged = refuse_keyword_miss(facts, judged, call, Some(callee));
    match judged {
        TargetAssertionShape::Observed { .. } => shape,
        TargetAssertionShape::DerivedBoundary {
            observed_call,
            boundary_call,
            discriminator,
            operand,
            value,
            ..
        } => {
            // An assertion that unwraps the promise itself (`.resolves`) would
            // need the matcher the shape does not carry.
            if Some(callee) != callable || waits_in_matcher(facts.finding) {
                return TargetAssertionShape::Unreachable {
                    shape: placeholder(callee),
                    observed_call,
                    discriminator,
                };
            }
            let boundary_call = format!("{wait}{boundary_call}");
            TargetAssertionShape::DerivedBoundary {
                shape: format!("expect({boundary_call}).toBe(expected)"),
                observed_call: stated.to_string(),
                boundary_call,
                discriminator,
                operand,
                value,
            }
        }
        refused => refused,
    }
}

fn waits_in_matcher(finding: &Finding) -> bool {
    finding.related_tests.iter().any(|test| {
        test.oracle.as_deref().is_some_and(|oracle| {
            [".resolves", ".rejects"]
                .iter()
                .any(|wait| oracle.contains(wait))
        })
    })
}

/// #21888: a complete packet would ask for `ser("a")` where the missing check
/// is `value == null`, a call that both versions answer alike.
pub(super) fn refuse_keyword_miss(
    facts: &BoundaryFacts<'_>,
    shape: TargetAssertionShape,
    observed: &str,
    callable: Option<&str>,
) -> TargetAssertionShape {
    let (TargetAssertionShape::Observed { .. }, Some((index, values))) =
        (&shape, typescript_boundary_keyword_fact(facts.finding))
    else {
        return shape;
    };
    // The shape repeats the owner call inside `!ser("c")`,
    // `ser("c") === false` or `ser("c") as T`, so judge that call.
    let call = match observed_owner_value(observed, callable) {
        ObservedOwnerValue::Text(text) => {
            value_preserving_core(&text).and_then(parse_static_call_expression)
        }
        ObservedOwnerValue::NotWholeOwnerCall => None,
    };
    match call.filter(|call| {
        call_callee_is_owner(&call.callee, callable) && argument_equals_none(call, index, values)
    }) {
        Some(call) => TargetAssertionShape::Unreachable {
            shape: format!(
                "expect({}(/* boundary input for {} */)).toBe(expected)",
                call.callee, facts.discriminator
            ),
            observed_call: observed.to_string(),
            discriminator: facts.discriminator.to_string(),
        },
        None => shape,
    }
}

/// Why the related test has no room for one more assertion, as the analyzer
/// states it. The repair of a changed `throw` names the class in the check
/// that is there, so it needs no room.
pub(super) fn no_room_for_a_second_check(finding: &Finding) -> Option<String> {
    if finding.probe.family == crate::domain::ProbeFamily::ErrorPath {
        return None;
    }
    let why = match evidence_value(finding, "typescript_oracle_second_check: ")? {
        "returned" => "returns its assertion, so a line added after it never runs",
        "counted" => "states how many assertions it makes, so one more turns it red",
        _ => return None,
    };
    Some(format!(
        "write the missing check as a test of its own before this repair can be handed to an \
         agent: the related test {why}"
    ))
}
