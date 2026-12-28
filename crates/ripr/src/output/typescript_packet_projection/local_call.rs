//! The call behind an asserted local (#22152, #22166).
//!
//! `const r = area(2, 3); expect(r).toBe(1);` observes only `r`, and a shape
//! that repeats `expect(r)` is the assertion the test already makes. The
//! analyzer states the call in `typescript_oracle_local_call`, so its input is
//! judged against the missing check as if the assertion held the call itself.

use super::{
    BoundaryReach, ObservedOwnerValue, StaticCall, StaticComparisonOp, TargetAssertionShape,
    TypeScriptBoundaryInputFact, TypeScriptBoundaryParametersFact, argument_equals_none,
    call_callee_is_owner, call_positions_are_stable, observed_owner_value,
    parameter_argument_values, parse_integer_literal, parse_static_call_expression,
    parse_static_comparison, parse_static_literal, single_evidence_value, split_static_comparison,
    static_argument_reaches_boundary, typescript_boundary_keyword_fact,
    typescript_target_assertion_shape_with_boundary_facts, value_preserving_core,
};
use crate::domain::{Finding, OracleKind, OracleStrength, RelatedTest};

/// What the target shape of one finding is judged by.
pub(super) struct BoundaryFacts<'a> {
    pub(super) finding: &'a Finding,
    pub(super) discriminator: &'a str,
    pub(super) input: Option<&'a TypeScriptBoundaryInputFact>,
    pub(super) parameters: Option<&'a TypeScriptBoundaryParametersFact>,
}

/// The shape for an assertion on a plain local, whose own reading `shape` is
/// `expect(local)`. It stands only when the call behind the local is known and
/// is shown to meet the missing check: any other `expect(local)` may be the
/// assertion the test already makes. `callable` is the name the packet's
/// test may call; a derived call of any other name is only a placeholder.
/// `target` is that test, and `holder` the one that holds the local.
pub(super) fn judge_local_call(
    facts: &BoundaryFacts<'_>,
    shape: TargetAssertionShape,
    callable: Option<&str>,
    target: &RelatedTest,
    holder: Option<&RelatedTest>,
    owner: Option<&str>,
) -> TargetAssertionShape {
    let discriminator = facts.discriminator;
    let operand = match split_static_comparison(discriminator) {
        Some((operand, ..)) => operand,
        None if holds_a_comparison(facts) => "the changed value",
        None => return shape,
    };
    if !matches!(shape, TargetAssertionShape::Observed { .. }) {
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
    let judged = match refuse_keyword_miss(facts, judged, call, Some(callee)) {
        // A missing check on the result is no input for the call to meet
        // (#22231): an exact check of the held value is its repair.
        TargetAssertionShape::UnboundOperand { .. } if !names_an_input(facts) => shape.clone(),
        judged => judged,
    };
    match judged {
        TargetAssertionShape::Observed { .. }
            if names_an_input(facts) && !meets_missing_check(facts, call) =>
        {
            TargetAssertionShape::UnboundOperand {
                shape: placeholder(callee),
                observed_call: stated.to_string(),
                discriminator: discriminator.to_string(),
                operand: operand.to_string(),
            }
        }
        TargetAssertionShape::Observed { .. }
            if pins_its_value(target) || holder.is_some_and(pins_its_value) =>
        {
            TargetAssertionShape::Unreachable {
                shape: format!(
                    "expect({callee}(/* input that tells the two versions apart */)).toBe(expected)"
                ),
                observed_call: stated.to_string(),
                discriminator: discriminator.to_string(),
            }
        }
        TargetAssertionShape::Observed { .. }
            if holder.is_some_and(|holder| std::ptr::eq(holder, target)) =>
        {
            shape
        }
        // The packet's test is another one, which has no such local.
        TargetAssertionShape::Observed { .. } if Some(callee) == callable => {
            TargetAssertionShape::Observed {
                shape: format!("expect({stated}).toBe(expected)"),
            }
        }
        TargetAssertionShape::Observed { .. } => TargetAssertionShape::NotWholeOwnerCall {
            shape: placeholder(callee),
            owner: callee.to_string(),
        },
        TargetAssertionShape::DerivedBoundary {
            observed_call,
            boundary_call,
            discriminator,
            operand,
            value,
            ..
        } => {
            if Some(callee) != callable {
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

/// Whether the test compares the result with an exact value already. The finding
/// says that this check cannot tell the two versions apart, so the same check
/// once more cannot either.
fn pins_its_value(test: &RelatedTest) -> bool {
    test.oracle_kind == OracleKind::ExactValue && test.oracle_strength == OracleStrength::Strong
}

/// Whether the missing check is about an input of the owner (`w == 10`). One
/// about its result (`return value == 7`, `total == 7`) asks for a stricter
/// check of the value the local already holds.
fn names_an_input(facts: &BoundaryFacts<'_>) -> bool {
    facts.finding.probe.family == crate::domain::ProbeFamily::Predicate
        || facts.input.is_some()
        || facts.parameters.is_some()
        || typescript_boundary_keyword_fact(facts.finding).is_some()
        || holds_a_comparison(facts)
}

/// Whether the changed value has a comparison in it, as in
/// `return w <= 10 || h > 100;` or `out.push(h, w <= 10);`: the call may give it
/// the same answer on both versions. The whole changed line is read, because
/// the missing check may name only the first part of the value. A shift, a type
/// argument and markup outside of a string count too.
fn holds_a_comparison(facts: &BoundaryFacts<'_>) -> bool {
    let compares = |text: &str| {
        let code = code_of(text).replace("=>", "");
        code.contains(['<', '>']) || code.contains("==") || code.contains("!=")
    };
    let missing = facts.discriminator;
    // `return value == <value>`: that `==` is the missing check's own.
    let value = missing.strip_prefix("return value == ").unwrap_or_else(|| {
        match missing.split_once(" == ") {
            Some((name, value)) if super::is_plain_identifier(name) => value,
            _ => missing,
        }
    });
    compares(value) || compares(behind_condition(&facts.finding.probe.expression))
}

/// The statement of `if (...) statement`, or the whole line. The condition says
/// when the changed value is used, not what it is.
fn behind_condition(line: &str) -> &str {
    let line = line.trim();
    let start = line.trim_start_matches(['}', ' ']);
    let start = start.strip_prefix("else ").unwrap_or(start).trim_start();
    let Some(condition) = start
        .strip_prefix("if")
        .map(str::trim_start)
        .filter(|rest| rest.starts_with('('))
    else {
        return line;
    };
    let mut depth = 0usize;
    for (at, c) in condition.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 1 => return &condition[at + 1..],
            ')' => depth -= 1,
            _ => {}
        }
    }
    ""
}

/// `expression` without the text of its strings and templates. The code inside
/// a template's `${}` stays. After a `/` a quote may belong to a regular
/// expression or a comment, so such an expression stays whole.
fn code_of(expression: &str) -> String {
    /// The text of a literal, by its quote, or the code of a `${}`, by its open
    /// braces.
    enum Inside {
        Text(char),
        Code(usize),
    }
    let mut inside: Vec<Inside> = Vec::new();
    let mut code = String::new();
    let mut chars = expression.chars().peekable();
    while let Some(c) = chars.next() {
        match inside.last_mut() {
            Some(Inside::Text(quote)) => {
                if c == '\\' {
                    chars.next();
                } else if c == *quote {
                    inside.pop();
                } else if *quote == '`' && c == '$' && chars.next_if_eq(&'{').is_some() {
                    inside.push(Inside::Code(0));
                }
                continue;
            }
            Some(Inside::Code(0)) if c == '}' => {
                inside.pop();
                continue;
            }
            Some(Inside::Code(depth)) => match c {
                '{' => *depth += 1,
                '}' => *depth -= 1,
                _ => {}
            },
            None => {}
        }
        match c {
            '/' => return expression.to_string(),
            '\'' | '"' | '`' => inside.push(Inside::Text(c)),
            _ => code.push(c),
        }
    }
    code
}

/// Whether the literal inputs of `call` meet the missing check. Only a fact of
/// the analysis side says which argument the comparison reads: without one,
/// the `10` of `area(10)` may belong to another parameter than `qty` in
/// `qty == 10`.
fn meets_missing_check(facts: &BoundaryFacts<'_>, call: &str) -> bool {
    let Some(call) = parse_static_call_expression(call).filter(call_positions_are_stable) else {
        return false;
    };
    if let Some((index, values)) = typescript_boundary_keyword_fact(facts.finding) {
        return argument_is_one_of(&call, index, values);
    }
    let Some(comparison) = parse_static_comparison(facts.discriminator, facts.parameters) else {
        return false;
    };
    if parameter_argument_values(&call, &comparison, facts.parameters).is_some() {
        return matches!(
            static_argument_reaches_boundary(&call, &comparison, facts.parameters),
            BoundaryReach::Hits
        );
    }
    facts.input.is_some_and(|fact| {
        !comparison.receiver_is_length
            && comparison.op == StaticComparisonOp::Equal
            && comparison.receiver == fact.parameter
            && call
                .args
                .get(fact.index)
                .and_then(|argument| parse_integer_literal(argument.trim()))
                == Some(fact.value)
    })
}

/// Whether the argument at `index` is one of the two compared values: the
/// written one and the one it replaced, where the two versions part.
fn argument_is_one_of(call: &StaticCall, index: usize, values: [&str; 2]) -> bool {
    call.args.get(index).is_some_and(|argument| {
        let argument = argument.trim();
        let literal = parse_static_literal(argument);
        values.iter().any(|value| {
            argument == *value
                || literal
                    .as_ref()
                    .zip(parse_static_literal(value))
                    .is_some_and(|(literal, value)| literal.runs_as(&value))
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
    let (
        TargetAssertionShape::Observed { .. } | TargetAssertionShape::UnboundOperand { .. },
        Some((index, values)),
    ) = (&shape, typescript_boundary_keyword_fact(facts.finding))
    else {
        return shape;
    };
    // The shape repeats the owner call inside `!ser("c")`,
    // `ser("c") === false` or `ser("c") as T`, so judge that call.
    let ObservedOwnerValue::Text(value) = observed_owner_value(observed, callable) else {
        return shape;
    };
    let Some(call) = value_preserving_core(&value)
        .and_then(parse_static_call_expression)
        .filter(|call| call_callee_is_owner(&call.callee, callable))
    else {
        return shape;
    };
    if argument_equals_none(&call, index, values) {
        return TargetAssertionShape::Unreachable {
            shape: format!(
                "expect({}(/* boundary input for {} */)).toBe(expected)",
                call.callee, facts.discriminator
            ),
            observed_call: observed.to_string(),
            discriminator: facts.discriminator.to_string(),
        };
    }
    // The missing check names only the written value, but the replaced one
    // shows the change as well (#22231).
    if call_positions_are_stable(&call) && argument_is_one_of(&call, index, values) {
        return TargetAssertionShape::Observed {
            shape: format!("expect({value}).toBe(expected)"),
        };
    }
    shape
}

/// Why the `target` test has no room for one more assertion, as the analyzer
/// states it. For a changed `throw` the analyzer names no class to check when a
/// second line would not fit, so that repair is not asked again here.
pub(super) fn no_room_for_a_second_check(
    finding: &Finding,
    target: &RelatedTest,
) -> Option<String> {
    if finding.probe.family == crate::domain::ProbeFamily::ErrorPath {
        return None;
    }
    // The lines of the target's own row, as `proof_row` reads a reference: up
    // to the next test of the file. Read once, because a file may state one
    // reason per test.
    let path = |file: &std::path::Path| file.to_string_lossy().replace('\\', "/");
    let file = path(&target.file);
    let next = finding
        .related_tests
        .iter()
        .filter(|row| row.line > target.line && path(&row.file) == file)
        .map(|row| row.line)
        .min()
        .unwrap_or(usize::MAX);
    let reason = finding
        .evidence
        .iter()
        .filter_map(|line| {
            line.strip_prefix("typescript_oracle_second_check: ")?
                .split_once(' ')
        })
        .find(|(_, reference)| {
            reference.rsplit_once(':').is_some_and(|(at, line)| {
                line.parse::<usize>()
                    .is_ok_and(|line| (target.line..next).contains(&line))
                    && at.replace('\\', "/") == file
            })
        })?
        .0;
    let why = match reason {
        "returned" => "returns its assertion, so a line added after it never runs",
        "counted" => "states how many assertions it makes, so one more turns it red",
        "hook_counted" => {
            "is in a file with a `beforeEach` that states how many assertions a test makes, so one \
             more may turn it red"
        }
        _ => return None,
    };
    Some(format!(
        "write the missing check as a test of its own before this repair can be handed to an \
         agent: the related test {why}"
    ))
}
