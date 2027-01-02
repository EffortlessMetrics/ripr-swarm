//! A changed comparison guard whose two outcomes both raise (#22412).
//!
//! When the edit only moves a comparison boundary (`n < 10` -> `n <= 10`) and
//! each side raises the same exception type with a different static message, a
//! `pytest.raises(..., match=...)` pins only the class if the pattern matches
//! both messages. The gate mirrors the message-only raise reading (#9185).

use super::argument_raise::literal_raise;
use super::{
    MessagePinGap, builtin_str_is_message, is_strong_error_variant, literal_message_pattern,
    pattern_is_literal, pattern_matches,
};
use crate::analysis::language::python::PythonAssertion;
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::PythonTest;
use crate::analysis::language::python::admission::nested_blocks;
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::boundary::{
    BoundaryActivation, ObservedCalls, PythonBoundaryEvidence,
    python_chained_guard_boundary_discriminator,
};
use crate::analysis::language::python::discriminators::python_boundary_discriminator;
use crate::analysis::language::python::discriminators::{
    first_python_string_literal, python_string_literal_value,
};
use crate::analysis::language::python::related_tests::{
    PythonRelatedCandidate, python_text_hides_code,
};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use crate::analysis::language::python::static_limits::python_callee_start_has_boundary;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Stmt};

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
        if !test_places_boundary_call(gate.owner, boundary, candidate.test, candidate.forwarder) {
            continue;
        }
        for assertion in &candidate.test.assertions {
            if !is_strong_error_variant(assertion) || !gate.focus.admits(assertion) {
                continue;
            }
            if !assertion_places_boundary_call(
                gate.owner,
                boundary,
                assertion,
                candidate.test,
                candidate.forwarder,
            ) {
                continue;
            }
            let pattern = literal_message_pattern(&assertion.text)?;
            saw_match = true;
            let verdict = if raises_assertion_pins_distinguish_arms(assertion, &arms) {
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
        if non_raise_arm_is_literal_return(&arms) {
            return None;
        }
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
    if !builtin_str_is_message(gate.owner, gate.owner_source, &arms.exception) {
        return None;
    }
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
    forwarder: Option<super::super::forwarder_rows::PythonForwarder<'_>>,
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
    body_places_boundary_call(&test.body_text, owner, literal, test, forwarder)
}

fn assertion_places_boundary_call(
    owner: &PythonOwner,
    boundary: &PythonBoundaryEvidence,
    assertion: &PythonAssertion,
    test: &PythonTest,
    forwarder: Option<super::super::forwarder_rows::PythonForwarder<'_>>,
) -> bool {
    let Some(discriminator) = boundary.discriminator.as_ref() else {
        return true;
    };
    let Some(literal) = discriminator.split("==").nth(1).map(str::trim) else {
        return false;
    };
    let gate_body = assertion
        .exception_body_end
        .map(|end| {
            assertion
                .gate_text
                .get(..end)
                .unwrap_or(assertion.gate_text.as_str())
        })
        .unwrap_or(assertion.gate_text.as_str());
    body_places_boundary_call(gate_body, owner, literal, test, forwarder)
}

fn body_places_boundary_call(
    body: &str,
    owner: &PythonOwner,
    literal: &str,
    test: &PythonTest,
    forwarder: Option<super::super::forwarder_rows::PythonForwarder<'_>>,
) -> bool {
    if test_body_contains_owner_call_with_literal(body, &owner.name, literal) {
        return true;
    }
    if let Some(forwarder) = forwarder {
        for name in forwarder.call_names(test) {
            if test_body_contains_owner_call_with_literal(body, &name, literal) {
                return true;
            }
        }
    }
    false
}

fn test_body_contains_owner_call_with_literal(body: &str, owner: &str, literal: &str) -> bool {
    for (idx, _) in body.match_indices(owner) {
        if python_text_hides_code(body, idx) || !python_callee_start_has_boundary(body, idx) {
            continue;
        }
        let after_name = body[idx + owner.len()..].trim_start();
        let Some(args) = after_name.strip_prefix('(') else {
            continue;
        };
        if let Some(first) = first_positional_argument(args)
            && call_argument_matches_boundary_literal(first, literal)
        {
            return true;
        }
    }
    false
}

fn first_positional_argument(args: &str) -> Option<&str> {
    let trimmed = args.trim_start();
    if trimmed.starts_with(')') {
        return None;
    }
    let mut depth = 0usize;
    let start = 0usize;
    for (byte_idx, ch) in trimmed.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    return Some(trimmed[start..byte_idx].trim());
                }
                depth -= 1;
            }
            ',' if depth == 0 => return Some(trimmed[start..byte_idx].trim()),
            _ => {}
        }
    }
    None
}

fn call_argument_matches_boundary_literal(arg: &str, literal: &str) -> bool {
    let arg = arg.trim();
    if arg == literal {
        return true;
    }
    python_string_literal_value(arg).is_some_and(|value| value == literal)
}

fn raises_assertion_pins_distinguish_arms(assertion: &PythonAssertion, arms: &GuardArms) -> bool {
    let (Some(true_message), Some(false_message)) =
        (arms.true_message.as_ref(), arms.false_message.as_ref())
    else {
        return false;
    };
    if assertion.exception_local_pins.iter().any(|pin| {
        comparison_literal_text(&pin.comparison).is_some_and(|literal| {
            equality_literal_distinguishes_arms(&literal, true_message, false_message)
        })
    }) {
        return true;
    }
    if let Some(members) = &assertion.exception_message_membership {
        let holds = |message: &str| members.iter().any(|member| member == message);
        if holds(true_message) ^ holds(false_message) {
            return true;
        }
    }
    if let Some(end) = assertion.exception_body_end
        && let Some(tail) = assertion
            .gate_text
            .get(end..)
            .map(str::trim)
            .filter(|tail| !tail.is_empty())
        && let Some(literal) = rule14_equality_literal(tail)
    {
        return equality_literal_distinguishes_arms(&literal, true_message, false_message);
    }
    false
}

fn comparison_literal_text(text: &str) -> Option<String> {
    first_python_string_literal(text).and_then(|spelled| python_string_literal_value(&spelled))
}

/// Rule-14 equalities and membership pins use exact message text, not `match=`
/// wildcard semantics.
fn equality_literal_distinguishes_arms(
    literal: &str,
    true_message: &str,
    false_message: &str,
) -> bool {
    let matches_true = literal == true_message;
    let matches_false = literal == false_message;
    matches_true ^ matches_false
}

fn rule14_equality_literal(text: &str) -> Option<String> {
    let Ok(Mod::Module(module)) = parse_module_result(
        std::path::Path::new("<rule14-equality>"),
        &format!("if 1:\n {text}\n"),
    ) else {
        return None;
    };
    let Stmt::If(header) = module.body.first()? else {
        return None;
    };
    let Stmt::Assert(assert_stmt) = header.body.first()? else {
        return None;
    };
    let Expr::Compare(compare) = assert_stmt.test.as_ref() else {
        return None;
    };
    if compare.ops.len() != 1 || !matches!(compare.ops[0], ast::CmpOp::Eq) {
        return None;
    };
    let literal = compare
        .comparators
        .iter()
        .chain(std::iter::once(compare.left.as_ref()))
        .find_map(|expr| match expr {
            Expr::Constant(ast::ExprConstant {
                value: Constant::Str(literal),
                ..
            }) => Some(literal.clone()),
            _ => None,
        })?;
    Some(literal)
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
        return classify_one_raise_arm_pattern(arms, pattern);
    };
    let matches_true = pattern_matches(pattern, true_message);
    let matches_false = pattern_matches(pattern, false_message);
    match (matches_true, matches_false) {
        (true, true) => PatternVerdict::SharedBoth,
        (false, false) => PatternVerdict::MatchesNeither,
        _ => PatternVerdict::Distinguishing,
    }
}

fn classify_one_raise_arm_pattern(arms: &GuardArms, pattern: &str) -> PatternVerdict {
    let Some((raise_message, unresolved_helper_on_non_raise_arm)) = one_raise_arm_messages(arms)
    else {
        return PatternVerdict::FailClosed;
    };
    if unresolved_helper_on_non_raise_arm {
        if !pattern_matches(pattern, raise_message) {
            return PatternVerdict::Distinguishing;
        }
        return PatternVerdict::FailClosed;
    }
    PatternVerdict::Distinguishing
}

fn one_raise_arm_messages(arms: &GuardArms) -> Option<(&str, bool)> {
    if let Some(true_message) = arms.true_message.as_ref()
        && arms.false_message.is_none()
    {
        return Some((
            true_message.as_str(),
            arms.other_non_raise_unresolved_helper_return,
        ));
    }
    if let Some(false_message) = arms.false_message.as_ref()
        && arms.true_message.is_none()
    {
        return Some((
            false_message.as_str(),
            arms.body_non_raise_unresolved_helper_return,
        ));
    }
    None
}

fn non_raise_arm_is_literal_return(arms: &GuardArms) -> bool {
    if arms.true_message.is_some() && arms.false_message.is_none() {
        return arms.other_non_raise_literal_return;
    }
    if arms.false_message.is_some() && arms.true_message.is_none() {
        return arms.body_non_raise_literal_return;
    }
    false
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
    /// Static raise message on the `if` body arm, when that arm raises.
    true_message: Option<String>,
    /// Static raise message on the else/follow arm, when that arm raises.
    false_message: Option<String>,
    body_non_raise_literal_return: bool,
    body_non_raise_unresolved_helper_return: bool,
    other_non_raise_literal_return: bool,
    other_non_raise_unresolved_helper_return: bool,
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
                let false_block = if !guard.orelse.is_empty() {
                    guard.orelse.as_slice()
                } else {
                    block.get(index + 1..)?
                };
                let body_effective =
                    effective_arm_raise(&guard.body, &module.body, arm_terminal_raise(&guard.body));
                let other_effective =
                    effective_arm_raise(false_block, &module.body, arm_terminal_raise(false_block));
                let (exception, true_message, false_message) =
                    match (&body_effective, &other_effective) {
                        (Some((exc1, msg1)), Some((exc2, msg2))) if exc1 == exc2 => {
                            (exc1.clone(), Some(msg1.clone()), Some(msg2.clone()))
                        }
                        (Some((exc, msg)), None) => (exc.clone(), Some(msg.clone()), None),
                        (None, Some((exc, msg))) => (exc.clone(), None, Some(msg.clone())),
                        _ => return None,
                    };
                let (
                    body_non_raise_literal_return,
                    body_non_raise_unresolved_helper_return,
                    other_non_raise_literal_return,
                    other_non_raise_unresolved_helper_return,
                ) = match (true_message.is_some(), false_message.is_some()) {
                    (true, false) => (
                        false,
                        false,
                        block_is_literal_return(false_block),
                        block_is_unresolved_module_helper_return(false_block, &module.body),
                    ),
                    (false, true) => (
                        block_is_literal_return(&guard.body),
                        block_is_unresolved_module_helper_return(&guard.body, &module.body),
                        false,
                        false,
                    ),
                    (true, true) => (false, false, false, false),
                    (false, false) => return None,
                };
                return Some(GuardArms {
                    exception,
                    true_message,
                    false_message,
                    body_non_raise_literal_return,
                    body_non_raise_unresolved_helper_return,
                    other_non_raise_literal_return,
                    other_non_raise_unresolved_helper_return,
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
    let is_owner = |function: &ast::StmtFunctionDef| {
        function.name.as_str() == owner.name
            && line_for_range_start(text, function.range) == owner.start_line
    };
    if let Some(function) = body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if is_owner(function) => Some(function),
        _ => None,
    }) {
        return Some(function);
    }
    body.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) => class.body.iter().find_map(|inner| match inner {
            Stmt::FunctionDef(function) if is_owner(function) => Some(function),
            _ => None,
        }),
        _ => None,
    })
}

fn block_is_literal_return(block: &[Stmt]) -> bool {
    match block {
        [
            Stmt::Return(ast::StmtReturn {
                value: Some(expr), ..
            }),
        ] => expr_is_static_literal(expr),
        _ => false,
    }
}

fn effective_arm_raise(
    block: &[Stmt],
    module_body: &[Stmt],
    inline_raise: Option<(String, String)>,
) -> Option<(String, String)> {
    inline_raise.or_else(|| block_resolved_helper_raise(block, module_body))
}

fn block_resolved_helper_raise(block: &[Stmt], module_body: &[Stmt]) -> Option<(String, String)> {
    let [
        Stmt::Return(ast::StmtReturn {
            value: Some(expression),
            ..
        }),
    ] = block
    else {
        return None;
    };
    let Expr::Call(call) = expression.as_ref() else {
        return None;
    };
    module_helper_terminal_raise(module_body, call)
}

fn module_helper_terminal_raise(
    module_body: &[Stmt],
    call: &ast::ExprCall,
) -> Option<(String, String)> {
    let Expr::Name(ast::ExprName { id, .. }) = call.func.as_ref() else {
        return None;
    };
    let helper = module_body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == id.as_str() => Some(function),
        _ => None,
    })?;
    arm_terminal_raise(&helper.body)
}

fn block_is_unresolved_module_helper_return(block: &[Stmt], module_body: &[Stmt]) -> bool {
    let [
        Stmt::Return(ast::StmtReturn {
            value: Some(expression),
            ..
        }),
    ] = block
    else {
        return false;
    };
    let Expr::Call(call) = expression.as_ref() else {
        return false;
    };
    let Expr::Name(ast::ExprName { id, .. }) = call.func.as_ref() else {
        return false;
    };
    module_body.iter().any(|stmt| {
        matches!(
            stmt,
            Stmt::FunctionDef(function) if function.name.as_str() == id.as_str()
        )
    }) && module_helper_terminal_raise(module_body, call).is_none()
}

fn expr_is_static_literal(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(_))
}

/// The exception class and literal message of the block's terminal `raise`, when
/// the block holds no earlier `return` and exactly one qualifying `raise`.
fn arm_terminal_raise(block: &[Stmt]) -> Option<(String, String)> {
    if block.iter().any(arm_block_has_nested_raise_or_return) {
        return None;
    }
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

fn arm_block_has_nested_raise_or_return(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::If(_)
        | Stmt::For(_)
        | Stmt::AsyncFor(_)
        | Stmt::While(_)
        | Stmt::Try(_)
        | Stmt::TryStar(_)
        | Stmt::With(_)
        | Stmt::AsyncWith(_) => nested_blocks(stmt).into_iter().any(|block| {
            block
                .iter()
                .any(|inner| matches!(inner, Stmt::Raise(_) | Stmt::Return(_)))
        }),
        _ => false,
    }
}
