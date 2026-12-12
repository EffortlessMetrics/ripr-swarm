//! Direct calls through parentheses and erased TypeScript syntax (#19168).

use super::runtime_expression;
use oxc_ast::ast::{CallExpression, Expression, Program};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::borrow::Cow;

/// The text readers of test bodies and assertion operands both look for
/// `name(`. Only the parser can tell `(f as T)(x)` from `(g as T)(f)`.
pub(super) fn direct_call_source<'s>(program: &Program<'_>, source: &'s str) -> Cow<'s, str> {
    // Avoid a second walk for files without a possible wrapped callee.
    if !source
        .match_indices('(')
        .any(|(at, _)| source[..at].trim_end().ends_with([')', '!']))
    {
        return Cow::Borrowed(source);
    }
    let mut calls = Calls {
        source,
        text: Cow::Borrowed(source),
    };
    calls.visit_program(program);
    calls.text
}

struct Calls<'s> {
    source: &'s str,
    text: Cow<'s, str>,
}

impl<'a> Visit<'a> for Calls<'_> {
    // Computed property names in a type literal do not execute.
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
            let after = self.source[end..call.span.end as usize].trim_start();
            if after.starts_with('(') {
                let open = call.span.end as usize - after.len();
                let spelling = &self.source[name.span.start as usize..name.span.end as usize];
                // Right-align the identifier against the argument list. Keep
                // byte offsets outside the wrapper and the original line count
                // even with multiline types or multibyte comments.
                let mut replacement: String = self.source[start..open]
                    .chars()
                    .filter(|ch| matches!(ch, '\n' | '\r'))
                    .collect();
                let spaces = open - start - spelling.len() - replacement.len();
                replacement.extend(std::iter::repeat_n(' ', spaces));
                replacement.push_str(spelling);
                self.text.to_mut().replace_range(start..open, &replacement);
            }
        }
        walk::walk_call_expression(self, call);
    }
}
