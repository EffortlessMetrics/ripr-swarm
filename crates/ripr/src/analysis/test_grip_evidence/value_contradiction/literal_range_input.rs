//! An owner call that reads the variable of a loop over a literal range
//! (#17829, RIPR-SPEC-0197).

use super::{
    Value, equality_assertion_shape, fold_expression, fold_function_value, invisibility_operands,
    outer_assertion_condition, owner_call_arguments, qualified_owner_call_arguments,
};
use crate::analysis::facts::{FunctionSummary, OracleFact, TestFact};
use crate::analysis::syntax::{LiteralRangeInputs, literal_range_inputs_at};
use std::collections::BTreeMap;
use std::rc::Rc;

/// How many calls of one assertion are read, from the first iteration on.
/// Every one of them runs, so stopping early can only miss a credit.
const CALLS_READ: usize = 1024;

/// Whether `assertion` may pin the owner as far as the literal-range loops
/// around it are concerned. An assertion outside such a loop, or whose
/// operands read nothing that varies between iterations, always may. Any
/// other one may only when it is an `assert_eq!` on one direct owner call
/// whose arguments fold from the loop variables, and at some value of the
/// ranges the owner returns different values before and after the change:
/// `for x in 0..2 { assert_eq!(half(x), 0) }` passes on `x / 2` and `x / 3`.
pub(in crate::analysis) fn literal_range_call_may_pin(
    owner: Option<&FunctionSummary>,
    baseline: Option<&str>,
    test: &TestFact,
    assertion: &OracleFact,
) -> bool {
    let Some(inputs) = varying_inputs(test, assertion) else {
        return true;
    };
    let equality = equality_assertion_shape(&assertion.text);
    let (Some(owner), Some(baseline), Some((false, _))) = (owner, baseline, equality) else {
        return false;
    };
    let operands = invisibility_operands(&assertion.text, &test.body);
    let mut calls = operands.iter().filter_map(|operand| {
        owner_call_arguments(&operand.text, &owner.name)
            .or_else(|| qualified_owner_call_arguments(&operand.text, &owner.name))
    });
    let (Some(arguments), None) = (calls.next(), calls.next()) else {
        return false;
    };
    let mut environments = vec![BTreeMap::new()];
    for (name, values) in &inputs.variables {
        environments = environments
            .iter()
            .flat_map(|environment: &BTreeMap<String, i128>| {
                values.clone().take(CALLS_READ).map(move |value| {
                    let mut environment = environment.clone();
                    environment.insert(name.clone(), value);
                    environment
                })
            })
            .take(CALLS_READ)
            .collect();
    }
    environments.iter().any(|environment| {
        let value = |body: &str| -> Option<Value> {
            let arguments: Option<Vec<i128>> = arguments
                .iter()
                .map(|argument| fold_expression(argument, environment))
                .collect();
            fold_function_value(body, &arguments?)
        };
        matches!(
            (value(&owner.body), value(baseline)),
            (Some(changed), Some(unchanged)) if changed != unchanged
        )
    })
}

/// Whether `assertion` compares something that varies between iterations of
/// a loop over a literal range, so a name it shares with the changed code
/// observes nothing by itself.
pub(in crate::analysis) fn literal_range_operands_vary(
    test: &TestFact,
    assertion: &OracleFact,
) -> bool {
    varying_inputs(test, assertion).is_some()
}

/// The inputs of the literal-range loops around `assertion` when one of its
/// operands (its message aside) reads a name that varies between iterations.
fn varying_inputs(test: &TestFact, assertion: &OracleFact) -> Option<Rc<LiteralRangeInputs>> {
    let line = assertion.line.checked_sub(test.start_line)?;
    let inputs = literal_range_inputs_at(&test.body, line)?;
    let varies = match equality_assertion_shape(&assertion.text) {
        Some((_, operands)) => operands.iter().take(2).any(|text| inputs.varies(text)),
        None => inputs.varies(
            &outer_assertion_condition(&assertion.text).unwrap_or_else(|| assertion.text.clone()),
        ),
    };
    varies.then_some(inputs)
}
