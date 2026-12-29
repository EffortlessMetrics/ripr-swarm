//! A changed comparison guard whose two outcomes both raise (#22412).
//!
//! When the edit only moves a comparison boundary (`n < 10` -> `n <= 10`) and
//! each side raises the same exception type with a different static message, a
//! `pytest.raises(..., match=...)` pins only the class if the pattern matches
//! both messages. The gate mirrors the message-only raise reading (#9185).

use super::argument_raise::literal_raise;
use super::{
    MessagePinGap, is_strong_error_variant, literal_message_pattern, pattern_is_literal,
    pattern_matches,
};
use crate::analysis::language::python::PythonAssertion;
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::PythonTest;
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::boundary::{
    BoundaryActivation, ObservedCalls, PythonBoundaryEvidence,
    python_chained_guard_boundary_discriminator,
};
use crate::analysis::language::python::discriminators::python_boundary_discriminator;
use crate::analysis::language::python::discriminators::{
    first_python_string_literal, python_string_literal_value,
};
use crate::analysis::language::python::related_tests::PythonRelatedCandidate;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use rustpython_parser::ast::{self, Mod, Stmt};

/// Inputs for [`python_guard_raise_match_gap`].
pub(in crate::analysis::language::python) struct GuardRaiseMatchGate<'a> {
    pub(in crate::analysis::language::python) owner: &'a PythonOwner,
    pub(in crate::analysis::language::python) owner_source: Option<&'a str>,
    pub(in crate::analysis::language::python) line: usize,
    pub(in crate::analysis::language::python) line_text: &'a str,
    pub(in crate::analysis::language::python) old_line_text: Option<&'a str>,
    pub(in crate::analysis::language::python) boundary: Option<&'a PythonBoundaryEvidence>,
    pub(in crate::analysis::language::python) related_candidates:
        &'a [PythonRelatedCandidate<'a>],
    pub(in crate::analysis::language::python) focus: &'a PythonAssertionFocus,
}

/// Evidence that every strong error-variant assertion uses a literal `match=`
/// pattern that accepts both arm messages alike.
pub(in crate::analysis::language::python) fn python_guard_raise_match_gap(
    gate: &GuardRaiseMatchGate<'_>,
) -> Option<MessagePinGap> {
    if gate.line_text.trim_start().starts_with("raise ") {
        return None;
    }
    let synthetic_boundary = gate
        .boundary
        .cloned()
        .or_else(|| {
            python_boundary_discriminator(gate.line_text).map(|discriminator| {
                PythonBoundaryEvidence {
                    activation: BoundaryActivation::Missing,
                    observed_calls: ObservedCalls::default(),
                    discriminator: Some(discriminator),
                    observed_values: Vec::new(),
                    reason: String::new(),
                }
            })
        })
        .or_else(|| {
            let discriminator =
                python_chained_guard_boundary_discriminator(gate.old_line_text?, gate.line_text)?;
            Some(PythonBoundaryEvidence {
                activation: BoundaryActivation::Missing,
                observed_calls: ObservedCalls::default(),
                discriminator: Some(discriminator),
                observed_values: Vec::new(),
                reason: String::new(),
            })
        });
    let boundary = synthetic_boundary.as_ref()?;
    let boundary_discriminator = boundary.discriminator.as_deref();
    let source = gate.owner_source?;
    let arms = read_guard_arm_messages(gate.owner, source, gate.line)?;
    let mut verdicts: Vec<(String, PatternVerdict)> = Vec::new();
    let mut saw_match = false;
    for candidate in gate
        .related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        if !test_places_boundary_call(gate.owner, boundary, candidate.test) {
            continue;
        }
        for assertion in &candidate.test.assertions {
            if !is_strong_error_variant(assertion) || !gate.focus.admits(assertion) {
                continue;
            }
            let pattern = literal_message_pattern(&assertion.text)?;
            saw_match = true;
            let verdict = if raises_assertion_pins_distinguish_arms(assertion, &arms)
                || witnessed_raises_body_distinguishes(
                    boundary,
                    gate.owner,
                    candidate.test,
                    assertion,
                    &arms,
                ) {
                PatternVerdict::Distinguishing
            } else {
                classify_pattern(&arms, &pattern)
            };
            verdicts.push((pattern, verdict));
        }
    }
    if !saw_match {
        return None;
    }
    if verdicts
        .iter()
        .any(|(_, verdict)| matches!(verdict, PatternVerdict::Distinguishing))
    {
        return None;
    }
    if let Some((pattern, _)) = verdicts
        .iter()
        .find(|(_, verdict)| matches!(verdict, PatternVerdict::FailClosed))
    {
        return fail_closed(&arms, pattern, boundary_discriminator);
    }
    let mut patterns: Vec<String> = verdicts
        .iter()
        .filter(|(_, verdict)| matches!(verdict, PatternVerdict::SharedBoth))
        .map(|(pattern, _)| pattern.clone())
        .collect();
    patterns.sort();
    patterns.dedup();
    if patterns.is_empty() {
        return None;
    }
    let names = patterns
        .iter()
        .map(|pattern| format!("`{pattern}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let true_message = arms.true_message.as_deref()?;
    let false_message = arms.false_message.as_deref()?;
    Some(MessagePinGap {
        discriminator: boundary_discriminator
            .map(str::to_string)
            .unwrap_or_else(|| format!("message {true_message:?}")),
        reason: format!(
            "every strong related error assertion pins `{exception}` with a literal message pattern ({names}) that matches the `{true_message}` and `{false_message}` outcomes alike, so it pins only the exception class",
            exception = arms.exception
        ),
        action: "Add a `match=` pattern that one raised message satisfies and the other does not.",
        matches_neither_only: false,
    })
}

fn test_places_boundary_call(
    owner: &PythonOwner,
    boundary: &PythonBoundaryEvidence,
    test: &PythonTest,
) -> bool {
    let Some(discriminator) = boundary.discriminator.as_ref() else {
        return matches!(
            boundary.activation,
            super::super::boundary::BoundaryActivation::Observed
        );
    };
    let Some(literal) = discriminator.split("==").nth(1).map(str::trim) else {
        return false;
    };
    let open = format!("{}({literal}", owner.name);
    test.body_text.contains(&open)
        || test.body_text.contains(&format!("{open},"))
        || test
            .body_text
            .contains(&format!("{}({literal})", owner.name))
}

fn witnessed_raises_body_distinguishes(
    boundary: &PythonBoundaryEvidence,
    owner: &PythonOwner,
    test: &PythonTest,
    header: &PythonAssertion,
    arms: &GuardArms,
) -> bool {
    let (Some(true_message), Some(false_message)) =
        (arms.true_message.as_ref(), arms.false_message.as_ref())
    else {
        return false;
    };
    let Some(end) = header.exception_body_end else {
        return false;
    };
    let Some(body) = header.gate_text.get(..end) else {
        return false;
    };
    test.assertions.iter().any(|inner| {
        if inner.line == header.line && inner.text == header.text {
            return false;
        }
        if inner.line <= header.line || !body.contains(&inner.text) {
            return false;
        }
        boundary.assertion_is_witnessed(owner, test, inner, false)
            && assertion_literal_distinguishes_arm_messages(inner, true_message, false_message)
    })
}

fn raises_assertion_pins_distinguish_arms(assertion: &PythonAssertion, arms: &GuardArms) -> bool {
    let (Some(true_message), Some(false_message)) =
        (arms.true_message.as_ref(), arms.false_message.as_ref())
    else {
        return false;
    };
    if assertion.exception_local_pins.iter().any(|pin| {
        comparison_literal_text(&pin.comparison).is_some_and(|literal| {
            literal_strings_differ_on_arms(&literal, true_message, false_message)
        })
    }) {
        return true;
    }
    if let Some(members) = &assertion.exception_message_membership {
        let covers = |message: &str| {
            members
                .iter()
                .any(|member| pattern_matches(member, message) || member.as_str() == message)
        };
        if covers(true_message) ^ covers(false_message) {
            return true;
        }
    }
    if let Some(end) = assertion.exception_body_end
        && let Some(tail) = assertion.gate_text.get(end..)
        && let Some(literal) = comparison_literal_text(tail)
    {
        return literal_strings_differ_on_arms(&literal, true_message, false_message);
    }
    false
}

fn comparison_literal_text(text: &str) -> Option<String> {
    first_python_string_literal(text).and_then(|spelled| python_string_literal_value(&spelled))
}

fn literal_strings_differ_on_arms(literal: &str, true_message: &str, false_message: &str) -> bool {
    let matches_true = pattern_matches(literal, true_message) || literal == true_message;
    let matches_false = pattern_matches(literal, false_message) || literal == false_message;
    matches_true ^ matches_false
}

fn assertion_literal_distinguishes_arm_messages(
    assertion: &PythonAssertion,
    true_message: &str,
    false_message: &str,
) -> bool {
    let Some(literal) = comparison_literal_text(&assertion.text) else {
        return false;
    };
    literal_strings_differ_on_arms(&literal, true_message, false_message)
}

enum PatternVerdict {
    Distinguishing,
    SharedBoth,
    /// The pattern does not match either static arm message.
    MatchesNeither,
    FailClosed,
}

fn classify_pattern(arms: &GuardArms, pattern: &str) -> PatternVerdict {
    if !pattern_is_literal(pattern) {
        return PatternVerdict::FailClosed;
    }
    let (Some(true_message), Some(false_message)) =
        (arms.true_message.as_ref(), arms.false_message.as_ref())
    else {
        let Some(true_message) = arms.true_message.as_ref() else {
            return PatternVerdict::FailClosed;
        };
        if arms.false_message.is_none() && !pattern_matches(pattern, true_message) {
            return PatternVerdict::Distinguishing;
        }
        return PatternVerdict::FailClosed;
    };
    let matches_true = pattern_matches(pattern, true_message);
    let matches_false = pattern_matches(pattern, false_message);
    match (matches_true, matches_false) {
        (true, true) => PatternVerdict::SharedBoth,
        (false, false) => PatternVerdict::MatchesNeither,
        _ => PatternVerdict::Distinguishing,
    }
}

fn fail_closed(
    arms: &GuardArms,
    pattern: &str,
    boundary_discriminator: Option<&str>,
) -> Option<MessagePinGap> {
    Some(MessagePinGap {
        discriminator: boundary_discriminator
            .map(str::to_string)
            .unwrap_or_else(|| {
                arms.true_message
                    .as_ref()
                    .map(|message| format!("message {message:?}"))
                    .unwrap_or_else(|| "the changed guard branch".to_string())
            }),
        reason: format!(
            "static evidence cannot establish that the literal message pattern `{pattern}` distinguishes the `{exception}` messages the two sides of the changed guard may raise",
            exception = arms.exception
        ),
        action: "Pass an input on the changed boundary and match a message pattern only one side raises.",
        matches_neither_only: false,
    })
}

struct GuardArms {
    exception: String,
    true_message: Option<String>,
    false_message: Option<String>,
}

/// The static literal messages each side of the changed `if` may raise.
fn read_guard_arm_messages(owner: &PythonOwner, source: &str, line: usize) -> Option<GuardArms> {
    let Ok(Mod::Module(module)) = parse_module_result(std::path::Path::new("<guard-arms>"), source)
    else {
        return None;
    };
    let text = SourceText::new(source);
    let function = find_owner_function(&module.body, owner, &text)?;
    let mut pending = vec![function.body.as_slice()];
    while let Some(block) = pending.pop() {
        for (index, stmt) in block.iter().enumerate() {
            if let Stmt::If(guard) = stmt
                && line_for_range_start(&text, guard.range) == line
            {
                let (exception, true_message) = arm_terminal_raise(&guard.body)?;
                let false_side = if !guard.orelse.is_empty() {
                    arm_terminal_raise(&guard.orelse)
                } else {
                    arm_terminal_raise(block.get(index + 1..)?)
                };
                let false_message = match false_side {
                    Some((exc2, false_message)) if exc2 == exception => Some(false_message),
                    Some(_) => return None,
                    None => None,
                };
                return Some(GuardArms {
                    exception,
                    true_message: Some(true_message),
                    false_message,
                });
            }
            match stmt {
                Stmt::Try(_) | Stmt::TryStar(_) | Stmt::With(_) | Stmt::AsyncWith(_) => {
                    return None;
                }
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
                Stmt::If(_) | Stmt::For(_) | Stmt::AsyncFor(_) | Stmt::While(_) => {
                    pending.extend(super::super::admission::nested_blocks(stmt));
                }
                _ => {}
            }
        }
    }
    None
}

fn find_owner_function<'a>(
    body: &'a [Stmt],
    owner: &PythonOwner,
    text: &SourceText<'_>,
) -> Option<&'a ast::StmtFunctionDef> {
    let matches_name = |function: &ast::StmtFunctionDef| function.name.as_str() == owner.name;
    let pick = |functions: Vec<&'a ast::StmtFunctionDef>| match functions.as_slice() {
        [function] => Some(*function),
        functions => functions
            .iter()
            .copied()
            .find(|function| line_for_range_start(text, function.range) == owner.start_line),
    };
    if let Some(function) = pick(
        body.iter()
            .filter_map(|stmt| match stmt {
                Stmt::FunctionDef(function) if matches_name(function) => Some(function),
                _ => None,
            })
            .collect(),
    ) {
        return Some(function);
    }
    body.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) => pick(
            class
                .body
                .iter()
                .filter_map(|inner| match inner {
                    Stmt::FunctionDef(function) if matches_name(function) => Some(function),
                    _ => None,
                })
                .collect(),
        ),
        _ => None,
    })
}

/// The exception class and literal message of the block's terminal `raise`, when
/// the block holds no earlier `return` and exactly one qualifying `raise`.
fn arm_terminal_raise(block: &[Stmt]) -> Option<(String, String)> {
    let mut returns = false;
    let mut found: Option<(String, String)> = None;
    for stmt in block {
        if matches!(stmt, Stmt::Return(_)) {
            returns = true;
        }
        if let Stmt::Raise(raise) = stmt
            && !returns
            && let Some(read) = literal_raise(raise)
        {
            if found.is_some() {
                return None;
            }
            found = Some(read);
        }
    }
    found
}
