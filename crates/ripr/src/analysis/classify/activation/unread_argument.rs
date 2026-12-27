//! #18858: a returned boundary comparison whose only owner inputs are
//! arguments ripr does not read.
//!
//! `over(*q)` after `let q = &11;`, `over(p.qty)`, `over(q as u32)` and a
//! table row name rebound in the loop body (`let q = 11;`) each pass one
//! definite value that no input row carries. A boundary edit (`>=` to `>`)
//! changes the result at the boundary value alone, so that call says nothing
//! about whether a test reaches the change. The predicate lens already
//! declines to credit it; the return-value lens used to fall through to its
//! "reachable tests can plausibly activate" default.

use super::{
    FunctionSummary, TestSummary, free_identifiers, function_parameters, is_free,
    owner_argument_values, owner_call_argument_rows, passes_literals_through,
    strip_literal_wrappers,
};

/// Why the changed returned comparison's input is unread, when a related
/// test calls `owner` directly and passes a parameter the comparison reads
/// an argument that is one definite value ripr does not read.
///
/// The caller asks only when no input row settled the boundary either way
/// (no observed boundary equality, no missing discriminator, no unresolved
/// boundary), so a readable call elsewhere keeps its own reading.
pub(in crate::analysis) fn definite_unread_argument_reason(
    owner: &FunctionSummary,
    comparison: &str,
    related_tests: &[&TestSummary],
) -> Option<String> {
    let parameters = function_parameters(owner);
    let compared = free_identifiers(comparison);
    let free_owner = is_free(owner);
    related_tests.iter().find_map(|test| {
        test.body_calls()
            .filter(|call| call.name == owner.name)
            .flat_map(|call| owner_call_argument_rows(&call.text, &owner.name, free_owner))
            .find_map(|arguments| {
                arguments.iter().enumerate().find_map(|(idx, argument)| {
                    let parameter = parameters.get(idx)?;
                    (compared.contains(parameter)
                        && is_unread(test, argument)
                        && is_definite(argument, |name| {
                            test.let_bindings.iter().any(|binding| binding.name == name)
                        }))
                    .then(|| reason(parameter, argument))
                })
            })
    })
}

/// Whether no input row carries `argument`, by the row reader's own rule
/// (`owner_row_argument_values`): it spells no value, or the literal it
/// holds is an operand of something that computes (`q[0]` passes no `0`).
/// An argument the row reader folds instead (`base + 1`) does give a row,
/// and that row settles the boundary before the caller asks here.
fn is_unread(test: &TestSummary, argument: &str) -> bool {
    owner_argument_values(test, argument).is_empty()
        || !passes_literals_through(strip_literal_wrappers(argument), 0)
}

/// Whether `argument` is one definite value: it reads at least one variable,
/// and every variable it reads is bound by a `let` in the test body. A loop
/// variable, a closure or test-function parameter and a constant are not
/// counted: the first three may stand for many values, and a constant has its
/// own reader.
fn is_definite(argument: &str, let_bound: impl Fn(&str) -> bool) -> bool {
    let names = free_identifiers(argument);
    !names.is_empty() && names.iter().all(|name| let_bound(name))
}

fn reason(parameter: &str, argument: &str) -> String {
    format!(
        "a related test passes `{parameter}` an argument (`{}`) whose value ripr does not read, so it cannot tell which side of the boundary that call reaches",
        argument.trim()
    )
}

#[cfg(test)]
mod tests;
