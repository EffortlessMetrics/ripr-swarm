//! Exception assertions whose expected message no raise of the owner
//! carries, under a call that evaluates another call first (#18850).
//!
//! `with pytest.raises(ValueError, match="invalid literal"): Config(int("x"))`
//! passes because `int("x")` raises before `Config.__init__` runs, so a
//! changed guard in the owner never executes and the test passes before and
//! after the edit. The exception class alone cannot tell the two sources
//! apart, but the message pattern can: when it matches none of the owner's
//! raise messages, the owner is not the established source.
//!
//! The gate only withholds, and only when static evidence reads everything
//! it needs: every strong error-variant assertion carries a literal pattern;
//! every `raise` of the owner is `raise Builtin("literal")` whose `str()` is
//! that literal, outside any `try` / `with`; the pattern matches none of
//! them; and the assertion's body passes a call result as an argument of
//! another call. Any other shape keeps the existing verdict.
//!
//! A changed `raise` line (#19721) reads the same way, with one more message:
//! the new source holds only the new message, but a pattern that matches the
//! old one does discriminate (the test fails after the edit), so the old
//! line must itself be `raise Builtin("literal")` and its message counts as
//! one the owner raises.

use super::{
    MessagePinGap, builtin_str_is_message, is_strong_error_variant, literal_message_pattern,
    pattern_is_literal, pattern_matches, related_tests_may_rebind, single_raise_message,
};
use crate::analysis::language::python::admission::nested_blocks;
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::module_constants::{visit_exprs_in_statements, walk_expr};
use crate::analysis::language::python::related_tests::PythonRelatedCandidate;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use crate::analysis::language::python::{PythonAssertion, PythonOwner, expr_full_name};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::path::Path;

/// Which line of the owner the edit changed.
#[derive(Clone, Copy)]
pub(in crate::analysis::language::python) enum ChangedLine<'a> {
    /// The header of an `if` / `elif` guard (#18850).
    Guard,
    /// A `raise` statement, with the text it had before the edit (#19721).
    Raise { old_line_text: &'a str },
}

/// Evidence that every strong error-variant assertion expects a message no
/// raise of `owner` carries while its body evaluates an argument call that
/// can raise first. `None` when any part is unreadable or any assertion's
/// pattern matches one of the owner's messages, including the old message of
/// a changed `raise` line.
pub(in crate::analysis::language::python) fn python_argument_raise_gap(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    changed: ChangedLine<'_>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<MessagePinGap> {
    let OwnerRaises {
        mut raises,
        guarded,
        on_line,
    } = owner_literal_raises(owner, owner_source, line)?;
    let named = match changed {
        ChangedLine::Guard => guarded,
        ChangedLine::Raise { old_line_text } => {
            // The new source holds only the new message. The old one is
            // also a message the owner raised: a pattern that matches it
            // fails after the edit, so it discriminates.
            let (_, new_message) = on_line?;
            // Only a plain literal reads here: an f-string or template old
            // message has no fixed text to match a pattern against.
            let (exception, message) = single_raise_message(old_line_text)?;
            if !message.holes.is_empty() {
                return None;
            }
            raises.push((exception, message.text));
            Some(new_message)
        }
    };
    let mut patterns: Vec<String> = Vec::new();
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        for assertion in &candidate.test.assertions {
            if !is_strong_error_variant(assertion) || !focus.admits(assertion) {
                continue;
            }
            let pattern = literal_message_pattern(&assertion.text)?;
            if !pattern_is_literal(&pattern)
                || raises
                    .iter()
                    .any(|(_, message)| pattern_matches(&pattern, message))
                || !body_passes_a_call_result(assertion)?
            {
                return None;
            }
            if !patterns.contains(&pattern) {
                patterns.push(pattern);
            }
        }
    }
    if patterns.is_empty()
        || raises.iter().any(|(exception, _)| {
            !builtin_str_is_message(owner, owner_source, exception)
                || related_tests_may_rebind(related_candidates, exception)
        })
    {
        return None;
    }
    let names = patterns
        .iter()
        .map(|pattern| format!("`{pattern}`"))
        .collect::<Vec<_>>()
        .join(", ");
    // Only the raise the changed guard controls, or the changed raise itself,
    // is named. Another guard's message would point the repair at a branch
    // the edit never touched.
    let discriminator = match named {
        Some(message) => format!("message {message:?}"),
        None => format!("an error `{}` raises itself", owner.name),
    };
    Some(MessagePinGap {
        action: "Pass literal arguments, and match a message this function raises.",
        discriminator,
        reason: format!(
            "every strong related error assertion expects a literal message pattern ({names}) that none of the messages `{}` raises matches, and its body passes another call's result as an argument, which is evaluated first and can raise the expected error itself, so the assertion is not established to observe this function",
            owner.name
        ),
        matches_neither_only: false,
    })
}

/// What [`owner_literal_raises`] read from the owner.
struct OwnerRaises {
    /// The `(exception, message)` of every `raise`.
    raises: Vec<(String, String)>,
    /// The message of the one raise the changed guard controls, if any.
    guarded: Option<String>,
    /// The `(exception, message)` of the raise that starts on the changed
    /// line, if any.
    on_line: Option<(String, String)>,
}

/// The `(exception, message)` of every `raise` in the owner when each is
/// `raise Exc("literal")` with no cause, and the owner holds no `try` /
/// `with` that could reshape a message. `None` for any other raise, an owner
/// without a raise, or an owner that cannot be found. The second value is
/// the message of the raise the changed guard controls: the one `raise`
/// that is a statement of the body of the `if` / `elif` whose header starts
/// on one-based `line`, when there is exactly one. The third is the raise
/// that starts on `line`.
fn owner_literal_raises(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
) -> Option<OwnerRaises> {
    let source = owner_source?;
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return None;
    };
    let text = SourceText::new(source);
    let is_owner = |function: &ast::StmtFunctionDef| {
        function.name.as_str() == owner.name
            && line_for_range_start(&text, function.range) == owner.start_line
    };
    let function = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if is_owner(function) => Some(function),
        Stmt::ClassDef(class) => class.body.iter().find_map(|inner| match inner {
            Stmt::FunctionDef(function) if is_owner(function) => Some(function),
            _ => None,
        }),
        _ => None,
    })?;
    let mut raises = Vec::new();
    let mut guarded: Option<String> = None;
    let mut on_line: Option<(String, String)> = None;
    let mut pending = vec![function.body.as_slice()];
    while let Some(block) = pending.pop() {
        for stmt in block {
            if let Stmt::If(guard) = stmt
                && line_for_range_start(&text, guard.range) == line
            {
                let mut under = guard.body.iter().filter_map(|inner| match inner {
                    Stmt::Raise(raise) => literal_raise(raise),
                    _ => None,
                });
                guarded = match (under.next(), under.next()) {
                    (Some((_, message)), None) => Some(message),
                    _ => None,
                };
            }
            match stmt {
                Stmt::Raise(raise) => {
                    let read = literal_raise(raise)?;
                    if line_for_range_start(&text, raise.range) == line {
                        on_line = Some(read.clone());
                    }
                    raises.push(read);
                }
                Stmt::Try(_) | Stmt::TryStar(_) | Stmt::With(_) | Stmt::AsyncWith(_) => {
                    return None;
                }
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
                _ => pending.extend(nested_blocks(stmt)),
            }
        }
    }
    (!raises.is_empty()).then_some(OwnerRaises {
        raises,
        guarded,
        on_line,
    })
}

/// The exception name and message of `raise Exc("literal")`.
fn literal_raise(raise: &ast::StmtRaise) -> Option<(String, String)> {
    if raise.cause.is_some() {
        return None;
    }
    let Expr::Call(call) = raise.exc.as_deref()? else {
        return None;
    };
    let ([Expr::Constant(constant)], []) = (call.args.as_slice(), call.keywords.as_slice()) else {
        return None;
    };
    let ast::Constant::Str(message) = &constant.value else {
        return None;
    };
    Some((expr_full_name(&call.func)?, message.clone()))
}

/// Whether the exception body of `assertion` holds a call one of whose
/// arguments is, or contains, another call. `None` when the body cannot be
/// read: no body, a comparison joined after a body with no recorded end, or
/// text that does not parse.
pub(in crate::analysis::language::python) fn body_passes_a_call_result(
    assertion: &PythonAssertion,
) -> Option<bool> {
    let body = exception_body_statements(assertion)?;
    let body =
        crate::analysis::language::python::exception_body_live::live_body_prefix_for_assertions(
            &body,
        );
    let mut found = false;
    visit_exprs_in_statements(body, &mut |expr| {
        let Expr::Call(call) = expr else {
            return;
        };
        let arguments = call
            .args
            .iter()
            .chain(call.keywords.iter().map(|keyword| &keyword.value));
        for argument in arguments {
            walk_expr(argument, &mut |inner| {
                found |= matches!(inner, Expr::Call(_));
            });
        }
    });
    Some(found)
}

/// The parsed statements of the exception body of `assertion`, up to its
/// recorded end. `None` when the body cannot be read: no body, a comparison
/// joined after a body with no recorded end, or text that does not parse.
pub(in crate::analysis::language::python) fn exception_body_statements(
    assertion: &PythonAssertion,
) -> Option<Vec<Stmt>> {
    exception_body_statements_from_gate(
        &assertion.gate_text,
        &assertion.text,
        assertion.exception_body_end,
        false,
    )
}

pub(in crate::analysis::language::python) fn exception_body_statements_from_gate(
    gate_text: &str,
    item_text: &str,
    exception_body_end: Option<usize>,
    reindent_first: bool,
) -> Option<Vec<Stmt>> {
    body_statements_from_gate(gate_text, item_text, exception_body_end, reindent_first)
}

/// [`exception_body_statements`] for a body whose recorded text lost the
/// first line's indentation (`check_retries(-1)` then `        Config(..)`):
/// the first line takes the second's indentation. Only the repair card's
/// description of the body reads this (#20225); credit keeps the strict
/// reading.
pub(in crate::analysis::language::python) fn exception_body_statements_reindented(
    assertion: &PythonAssertion,
) -> Option<Vec<Stmt>> {
    exception_body_statements_from_gate(
        &assertion.gate_text,
        &assertion.text,
        assertion.exception_body_end,
        true,
    )
}

fn body_statements_from_gate(
    gate_text: &str,
    item_text: &str,
    exception_body_end: Option<usize>,
    reindent_first: bool,
) -> Option<Vec<Stmt>> {
    let rest = gate_text.strip_prefix(item_text)?.strip_prefix('\n')?;
    let start = gate_text.len() - rest.len();
    // The recorded body end excludes the rule 14 comparison joined after the
    // `with` block (#19746 item 5). A fact without it cannot tell that
    // comparison from the body, so an `assert` line keeps it unreadable.
    let rest = match exception_body_end.filter(|end| (start..=gate_text.len()).contains(end)) {
        Some(end) => gate_text.get(start..end)?,
        None if rest
            .lines()
            .any(|line| line.trim_start().starts_with("assert ")) =>
        {
            return None;
        }
        None => rest,
    };
    parse_exception_body_rest(rest, false)
        .or_else(|| {
            pad_unindented_first_line(rest)
                .and_then(|fixed| parse_exception_body_rest(&fixed, false))
        })
        .or_else(|| parse_exception_body_rest(rest, reindent_first))
}

/// When `text_for_range` drops indent on the first body line only (#22171).
fn pad_unindented_first_line(rest: &str) -> Option<String> {
    let indents: Vec<usize> = rest
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .collect();
    let (&first, followers) = indents.split_first()?;
    let follower_min = *followers.iter().min()?;
    if first >= follower_min {
        return None;
    }
    let extra = follower_min - first;
    let mut padded_first = false;
    let mut out = Vec::new();
    for line in rest.lines() {
        if line.trim().is_empty() {
            out.push(String::new());
        } else if !padded_first {
            padded_first = true;
            out.push(format!("{}{line}", " ".repeat(extra)));
        } else {
            out.push(line.to_string());
        }
    }
    Some(out.join("\n"))
}

fn parse_exception_body_rest(rest: &str, reindent_first: bool) -> Option<Vec<Stmt>> {
    let mut lines: Vec<String> = rest
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect();
    if lines.is_empty() {
        return Some(Vec::new());
    }
    if reindent_first && lines.len() > 1 {
        let second_indent = lines[1].len() - lines[1].trim_start().len();
        let first = lines[0].trim_start();
        lines[0] = format!("{}{first}", " ".repeat(second_indent));
    }
    let min_leading = lines
        .iter()
        .map(|line| line.len() - line.trim_start().len())
        .min()?;
    let suite: String = lines
        .iter()
        .map(|line| {
            let text = line.get(min_leading..).unwrap_or(line.as_str());
            format!("    {text}\n")
        })
        .collect();
    let source = format!("if 1:\n{suite}");
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<exception-body>"), &source)
    else {
        return None;
    };
    let Stmt::If(header) = module.body.into_iter().next()? else {
        return None;
    };
    Some(header.body)
}
