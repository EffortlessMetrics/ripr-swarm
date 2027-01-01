//! Direct calls through parentheses and erased TypeScript syntax (#19168).

use super::{TypeScriptTest, runtime_expression};
use oxc_ast::ast::{CallExpression, Comment, Declaration, Expression, Function, Program};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::borrow::Cow;

/// File guards locate each registration by matching its exact source.
/// Retain projected calls only for reach and the already-read assertions.
/// Other reach masks may have removed dead calls and must survive.
pub(super) fn restore_registration(
    test: &mut TypeScriptTest,
    original: &str,
    call: &CallExpression<'_>,
    referenced: Option<&Function<'_>>,
) {
    let registration = call.span.source_text(original);
    let body = match referenced {
        Some(function) => Cow::Owned(format!(
            "{registration}\n{}",
            function.span.source_text(original)
        )),
        None => Cow::Borrowed(registration),
    };
    if test.body_text != body {
        let projected = std::mem::replace(&mut test.body_text, body.into_owned());
        test.reach_body_text.get_or_insert(projected);
    }
}

/// The text readers of test bodies and assertion operands both look for
/// `name(`. Only the parser can tell `(f as T)(x)` from `(g as T)(f)`.
pub(super) fn direct_call_source<'s>(program: &Program<'_>, source: &'s str) -> Cow<'s, str> {
    // Avoid a second walk for files without a possible wrapped callee.
    if !source
        .match_indices([')', '!'])
        .any(|(at, _)| source[at + 1..].trim_start().starts_with(['(', '/']))
    {
        return Cow::Borrowed(source);
    }
    let mut calls = Calls {
        source,
        text: Cow::Borrowed(source),
        comments: &program.comments,
    };
    calls.visit_program(program);
    calls.text
}

struct Calls<'s, 'a> {
    source: &'s str,
    text: Cow<'s, str>,
    comments: &'a [Comment],
}

impl Calls<'_, '_> {
    /// Skip only parser-confirmed comments between the callee and arguments.
    fn open_paren(&self, end: usize, call_end: usize) -> Option<usize> {
        let mut after = self.source.get(end..call_end)?.trim_start();
        if after.starts_with('/') {
            let first = self
                .comments
                .partition_point(|c| (c.span.start as usize) < end);
            for comment in &self.comments[first..] {
                if comment.span.start as usize != call_end - after.len() {
                    break;
                }
                after = self
                    .source
                    .get(comment.span.end as usize..call_end)?
                    .trim_start();
            }
        }
        after.starts_with('(').then_some(call_end - after.len())
    }
}

impl<'a> Visit<'a> for Calls<'_, '_> {
    // Computed keys inside erased types and ambient declarations do not run.
    fn visit_declaration(&mut self, declaration: &Declaration<'a>) {
        if !declaration.is_type() && !declaration.declare() {
            walk::walk_declaration(self, declaration);
        }
    }

    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !call.optional
            && call.type_arguments.is_none()
            && !matches!(call.callee, Expression::Identifier(_))
            && let Expression::Identifier(name) = runtime_expression(&call.callee)
        {
            let span = call.callee.span();
            let start = span.start as usize;
            let end = span.end as usize;
            if let Some(open) = self.open_paren(end, call.span.end as usize) {
                let spelling = &self.source[name.span.start as usize..name.span.end as usize];
                // Keep "name(" together on the first line. Some readers
                // reparse the body, and a newline after `return` would end
                // the statement. Preserve every argument's line and offset.
                let breaks: String = self.source[start..open]
                    .chars()
                    .filter(|ch| matches!(ch, '\n' | '\r'))
                    .collect();
                let spaces = open - start - spelling.len() - breaks.len();
                let mut replacement = String::with_capacity(open + 1 - start);
                replacement.extend(std::iter::repeat_n(' ', spaces));
                replacement.push_str(spelling);
                replacement.push('(');
                replacement.push_str(&breaks);
                self.text.to_mut().replace_range(start..=open, &replacement);
            }
        }
        walk::walk_call_expression(self, call);
    }
}
