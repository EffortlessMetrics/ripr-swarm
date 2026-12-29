//! #22501. An inline if and its three-line form describe one exit.
//! Token alignment can pair the inline statement with either the condition
//! or the return. Read both complete branches before folding either line.

use super::*;
use oxc_ast::ast::{IfStatement, ReturnStatement};

/// U+FEFF is whitespace in JavaScript even between two comments.
pub(super) fn trim_js_space(text: &str) -> &str {
    text.trim_start_matches(|ch| {
        oxc_syntax::identifier::is_white_space(ch)
            || oxc_syntax::line_terminator::is_line_terminator(ch)
    })
}

/// The probe filter and both parsed guard prefixes must agree on where
/// leading block comments end. Stop at the first token outside a comment.
pub(super) fn after_block_comments(text: &str) -> Option<&str> {
    let mut code = trim_js_space(text);
    while let Some(comment) = code.strip_prefix("/*") {
        let (_, rest) = comment.split_once("*/")?;
        code = trim_js_space(rest);
    }
    Some(code)
}

#[derive(Clone, Copy)]
pub(super) struct Edit {
    pub start: usize,
    old_end: usize,
}

impl Edit {
    /// Only one uninterrupted replacement in the file. This cheap filter
    /// admits a pair for inspection, never for credit.
    pub(super) fn candidate(changed: &ChangedFile) -> Option<Self> {
        let old = changed.removed_lines.as_slice();
        let new = changed.added_lines.as_slice();
        let (inline, header, arm, close) = match (old, new) {
            ([one], [head, ret, end]) | ([head, ret, end], [one]) => (one, head, ret, end),
            _ => return None,
        };
        let start = inline.line;
        (start == header.line
            && start.checked_add(1) == Some(arm.line)
            && start.checked_add(2) == Some(close.line)
            && old.iter().all(|row| row.new_side_line == start)
            && new.iter().all(|row| row.new_side_line == row.line)
            && inline.text.contains("if")
            && inline.text.contains("return")
            && header.text.contains("if")
            && header.text.contains('{')
            && arm.text.contains("return")
            && close.text.contains('}'))
        .then_some(Self {
            start,
            old_end: old.last()?.line,
        })
    }

    pub(super) fn old_lines(self) -> std::ops::RangeInclusive<usize> {
        self.start..=self.old_end
    }

    pub(super) fn same_exit(
        self,
        old: &IfStatement<'_>,
        previous: &str,
        new: &IfStatement<'_>,
        source: &str,
        base: usize,
        parameter: &str,
    ) -> bool {
        let arm = |branch: &IfStatement<'_>, text: &str, end: usize| {
            let lines = SourceText::new(text);
            let line = |offset: u32| base + lines.line_for_offset(offset as usize) - 1;
            let ret = sole_return(branch)?;
            compared_with(&branch.test, parameter)?;
            let preceding = text
                .get(..branch.span.start as usize)?
                .rsplit('\n')
                .next()?;
            if !after_block_comments(preceding)?.is_empty()
                || branch.alternate.is_some()
                || line(branch.span.start) != self.start
                || line(branch.test.span().end) != self.start
                || line(branch.span.end) != end
                || line(ret.span.start) != self.start + usize::from(end != self.start)
            {
                return None;
            }
            let value = ret.argument.as_ref()?;
            literal_number(value)?;
            Some(value.span())
        };
        let end = if self.old_end == self.start {
            self.start + 2
        } else {
            self.start
        };
        arm(old, previous, self.old_end)
            .zip(arm(new, source, end))
            .is_some_and(|(a, b)| a.source_text(previous) == b.source_text(source))
    }
}

pub(super) fn sole_return<'a, 'b>(branch: &'b IfStatement<'a>) -> Option<&'b ReturnStatement<'a>> {
    match &branch.consequent {
        Statement::ReturnStatement(ret) => Some(ret),
        Statement::BlockStatement(block) => match block.body.as_slice() {
            [Statement::ReturnStatement(ret)] => Some(ret),
            _ => None,
        },
        _ => None,
    }
}

/// A call with a known argument can also be checked against an expression
/// such as 5 + 5. Require a finite Number with no ambient bindings or calls.
/// This evidence never supplies a replacement argument.
pub(super) fn constant_limit(test: &Expression<'_>, name: &str) -> bool {
    let Some(limit) = compared_with(test, name) else {
        return false;
    };
    pure(limit, 0)
        && matches!(
            literal_eval::evaluate(limit, &literal_eval::Env::new(), 0),
            Some(literal_eval::Val::Num(n)) if safe(n)
        )
}

/// Keep the existing repair scope for a moved literal on a braced header.
/// An operator edit or a joined line can still have an actual observer.
pub(super) fn can_suggest(old: &Expression<'_>, new: &IfStatement<'_>) -> bool {
    matches!(
        (old.get_inner_expression(), new.test.get_inner_expression(), &new.consequent),
        (Expression::BinaryExpression(a), Expression::BinaryExpression(b), Statement::BlockStatement(_))
        if a.operator == b.operator
            && matches!(a.left.get_inner_expression(), Expression::Identifier(_))
                == matches!(b.left.get_inner_expression(), Expression::Identifier(_))
    )
}
