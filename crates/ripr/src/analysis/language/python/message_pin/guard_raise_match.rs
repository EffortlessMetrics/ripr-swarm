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
use crate::analysis::language::python::module_constants::visit_statements;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{
    SourceText, line_for_range_start, test_body,
};
use crate::analysis::language::python::static_limits::python_callee_start_has_boundary;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};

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
            if !assertion_places_boundary_call(gate.owner, boundary, assertion) {
                continue;
            }
            let pattern = literal_message_pattern(&assertion.text)?;
            saw_match = true;
            let verdict = if raises_assertion_pins_distinguish_arms(assertion, &arms)
                || post_block_assertion_distinguishes_arms(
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
        if arms.false_message.is_none() && arms.false_arm_literal_return {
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
    test_body_contains_owner_call_with_literal(&test.body_text, &owner.name, literal)
}

fn assertion_places_boundary_call(
    owner: &PythonOwner,
    boundary: &PythonBoundaryEvidence,
    assertion: &PythonAssertion,
) -> bool {
    let Some(discriminator) = boundary.discriminator.as_ref() else {
        return true;
    };
    let Some(literal) = discriminator.split("==").nth(1).map(str::trim) else {
        return false;
    };
    let gate_body = assertion
        .exception_body_end
        .map(|end| assertion.gate_text.get(..end).unwrap_or(assertion.gate_text.as_str()))
        .unwrap_or(assertion.gate_text.as_str());
    test_body_contains_owner_call_with_literal(gate_body, &owner.name, literal)
}

fn test_body_contains_owner_call_with_literal(body: &str, owner: &str, literal: &str) -> bool {
    for (idx, _) in body.match_indices(owner) {
        if python_text_hides_code(body, idx)
            || !python_callee_start_has_boundary(body, idx)
        {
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

fn post_block_assertion_distinguishes_arms(
    test: &PythonTest,
    header: &PythonAssertion,
    arms: &GuardArms,
) -> bool {
    let (Some(true_message), Some(false_message)) =
        (arms.true_message.as_ref(), arms.false_message.as_ref())
    else {
        return false;
    };
    let Some(bound) = raises_bound_name(test, header) else {
        return false;
    };
    let with_last_line = with_statement_last_source_line(test, header.line);
    test.assertions.iter().any(|inner| {
        if inner.line == header.line && inner.text == header.text {
            return false;
        }
        inner.line > with_last_line
            && post_block_assertion_reads_bound_exception(inner, bound.as_str())
            && assertion_literal_distinguishes_arm_messages(inner, true_message, false_message)
    })
}

/// The last source line of the `with` suite, in file line numbers. Converts
/// `with_line` through `test.line` before indexing `test.body_text`.
fn with_statement_last_source_line(test: &PythonTest, with_line: usize) -> usize {
    let lines: Vec<&str> = test.body_text.lines().collect();
    let Some(with_idx) = with_line.checked_sub(test.line).filter(|idx| *idx < lines.len()) else {
        return with_line;
    };
    let header = lines[with_idx];
    let header_indent = source_line_indent(header);
    if inline_suite_follows_with_colon(header) {
        return with_line;
    }
    let mut last_body_idx = with_idx;
    for (idx, line) in lines.iter().enumerate().skip(with_idx + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if source_line_indent(line) <= header_indent {
            break;
        }
        last_body_idx = idx;
    }
    test.line + last_body_idx
}

fn inline_suite_follows_with_colon(line: &str) -> bool {
    let Some(colon_idx) = suite_header_colon_index(line) else {
        return false;
    };
    let after = line[colon_idx + 1..].trim();
    !(after.is_empty() || after.starts_with('#'))
}

/// The colon that ends a compound-statement header on one physical line.
fn suite_header_colon_index(line: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut comment = false;
    for (index, ch) in line.char_indices() {
        if comment {
            continue;
        }
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '#' => comment = true,
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0
                && line
                    .get(index + 1..)
                    .is_none_or(|rest| !rest.starts_with('=')) =>
            {
                return Some(index);
            }
            _ => {}
        }
    }
    None
}

fn raises_bound_name(test: &PythonTest, header: &PythonAssertion) -> Option<String> {
    let source = SourceText::new(&test.body_text);
    let body = test_body(test)?;
    with_optional_var_at_file_line(&body, test.line, header.line, &source)
}

fn with_optional_var_at_file_line(
    statements: &[Stmt],
    test_line: usize,
    file_line: usize,
    source: &SourceText<'_>,
) -> Option<String> {
    let mut found = None;
    visit_statements(statements, &mut |stmt| {
        if found.is_some() {
            return;
        }
        let Stmt::With(with) = stmt else {
            return;
        };
        let stmt_line = test_line.saturating_add(line_for_range_start(source, with.range()));
        if stmt_line != file_line {
            return;
        }
        let Some(Expr::Name(name)) = with
            .items
            .first()
            .and_then(|item| item.optional_vars.as_deref())
        else {
            return;
        };
        found = Some(name.id.to_string());
    });
    found
}

fn post_block_assertion_reads_bound_exception(
    assertion: &PythonAssertion,
    bound: &str,
) -> bool {
    if assertion
        .exception_local_pins
        .iter()
        .any(|pin| local_pin_reads_bound(&pin.comparison, bound))
    {
        return true;
    }
    assertion_text_reads_bound_exception(&assertion.text, bound)
}

fn local_pin_reads_bound(comparison: &str, bound: &str) -> bool {
    assertion_text_reads_bound_exception(comparison, bound)
}

fn assertion_text_reads_bound_exception(text: &str, bound: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(
        std::path::Path::new("<post-block-assertion>"),
        &format!("if 1:\n {text}\n"),
    ) else {
        return false;
    };
    let Some(Stmt::If(header)) = module.body.first() else {
        return false;
    };
    header
        .body
        .iter()
        .any(|stmt| statement_reads_bound_exception(stmt, bound))
}

fn statement_reads_bound_exception(stmt: &Stmt, bound: &str) -> bool {
    match stmt {
        Stmt::Assert(assert_stmt) => expr_reads_bound_exception(&assert_stmt.test, bound),
        _ => false,
    }
}

fn expr_reads_bound_exception(expr: &Expr, bound: &str) -> bool {
    match expr {
        Expr::Compare(compare) => std::iter::once(compare.left.as_ref())
            .chain(compare.comparators.iter())
            .any(|side| raises_error_read(side, bound)),
        _ => raises_error_read(expr, bound),
    }
}

fn raises_error_read(expr: &Expr, bound: &str) -> bool {
    if matches!(expr, Expr::Attribute(attribute)
        if matches!(attribute.attr.as_str(), "value" | "exception")
            && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == bound))
    {
        return true;
    }
    if let Expr::Call(call) = expr
        && matches!(call.func.as_ref(), Expr::Name(name) if matches!(name.id.as_str(), "str" | "repr"))
        && call.args.len() == 1
    {
        return raises_error_read(&call.args[0], bound)
            || error_args_read(&call.args[0], bound);
    }
    error_args_read(expr, bound)
}

fn error_args_read(expr: &Expr, bound: &str) -> bool {
    match expr {
        Expr::Attribute(attribute) if attribute.attr.as_str() == "args" => {
            raises_error_read(attribute.value.as_ref(), bound)
        }
        Expr::Subscript(subscript) => error_args_read(subscript.value.as_ref(), bound),
        _ => false,
    }
}

fn source_line_indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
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
        && let Some(literal) = post_block_equality_literal(tail)
    {
        return equality_literal_distinguishes_arms(&literal, true_message, false_message);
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

fn assertion_literal_distinguishes_arm_messages(
    assertion: &PythonAssertion,
    true_message: &str,
    false_message: &str,
) -> bool {
    let Some(literal) = post_block_equality_literal(&assertion.text) else {
        return false;
    };
    equality_literal_distinguishes_arms(&literal, true_message, false_message)
}

fn post_block_equality_literal(text: &str) -> Option<String> {
    let Ok(Mod::Module(module)) = parse_module_result(
        std::path::Path::new("<post-block-equality>"),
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
    false_arm_literal_return: bool,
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
                let false_block = if !guard.orelse.is_empty() {
                    guard.orelse.as_slice()
                } else {
                    block.get(index + 1..)?
                };
                let false_side = arm_terminal_raise(false_block);
                let false_message = match false_side {
                    Some((exc2, false_message)) if exc2 == exception => Some(false_message),
                    Some(_) => return None,
                    None => None,
                };
                let false_arm_literal_return =
                    false_message.is_none() && block_is_literal_return(false_block);
                return Some(GuardArms {
                    exception,
                    true_message: Some(true_message),
                    false_message,
                    false_arm_literal_return,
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
