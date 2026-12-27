//! The conditions an expression needs before a changed part of it runs
//! (#20697).
//!
//! ```ts
//! lines.push(`${name}${version ? ` v${version}` : ""}`);
//! ```
//!
//! An edit inside the template after `?` runs only when `version` is truthy.
//! `if` arms are read by `guard_entry_guard`; this module reads the arms a
//! single line can hold: `cond ? a : b`, `cond && a` and `cond || a`. The
//! conditions go to the same literal evaluator, which excludes a call only on
//! proof.
//!
//! The changed text must sit wholly inside an arm in the old file and in the
//! new one, under the same conditions, and in no function nested in the owner
//! (a nested parameter could hide the owner's).

use super::guard_entry_guard::GuardCondition;
use super::{Parser, parse_on_worker, source_type_for};
use oxc_ast::ast::{ArrowFunctionExpression, Expression, Function, LogicalOperator};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;
use std::path::Path;

/// The conditions, outermost first, under which the changed part of 1-based
/// `line` runs. Empty when the edit is in no arm or cannot be placed.
pub(super) fn changed_arm_conditions(
    file: &Path,
    source: &str,
    owner_start_line: usize,
    line: usize,
    old_line: &str,
    new_line: &str,
) -> Vec<GuardCondition> {
    let (old, new) = (old_line.trim(), new_line.trim());
    if old == new || !["?", "&&", "||"].iter().any(|op| new.contains(op)) {
        return Vec::new();
    }
    let Some(index) = line.checked_sub(1) else {
        return Vec::new();
    };
    let offset_of = |wanted: usize| -> usize {
        source
            .split_inclusive('\n')
            .take(wanted)
            .map(str::len)
            .sum::<usize>()
    };
    let line_start = offset_of(index);
    let Some(text) = source.lines().nth(index).filter(|text| text.trim() == new) else {
        return Vec::new();
    };
    let start = line_start + text.len() - text.trim_start().len();
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let old_source = format!("{}{old}{}", &source[..start], &source[start + new.len()..]);
    let owner_start = offset_of(owner_start_line.saturating_sub(1));
    let read = |text: &str, line_text: &str| {
        arm_conditions(
            file,
            text,
            owner_start,
            start + prefix,
            start + line_text.len() - suffix,
        )
    };
    let Some(conditions) = read(source, new).filter(|conditions| !conditions.is_empty()) else {
        return Vec::new();
    };
    if read(&old_source, old).as_ref() != Some(&conditions) {
        return Vec::new();
    }
    conditions
        .into_iter()
        .map(|(text, want)| GuardCondition::expression_arm(text, want))
        .collect()
}

/// The arm conditions around the bytes `from..to` of `source`, or `None` when
/// the file does not parse or a function nested in the owner holds them.
fn arm_conditions(
    file: &Path,
    source: &str,
    owner_start: usize,
    from: usize,
    to: usize,
) -> Option<Vec<(String, bool)>> {
    parse_on_worker(file, source, move |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut arms = Arms {
            source: text,
            owner_start,
            from,
            to,
            functions: 0,
            conditions: Vec::new(),
        };
        arms.visit_program(&parsed.program);
        (arms.functions == 1).then_some(arms.conditions)
    })
    .ok()
    .flatten()
}

struct Arms<'s> {
    source: &'s str,
    owner_start: usize,
    from: usize,
    to: usize,
    /// Functions of the owner's lines that hold the edit; one is the owner.
    functions: usize,
    conditions: Vec<(String, bool)>,
}

impl Arms<'_> {
    fn holds(&self, span: oxc_span::Span) -> bool {
        span.start as usize <= self.from && self.to <= span.end as usize
    }

    fn enter_function(&mut self, span: oxc_span::Span) {
        if span.start as usize >= self.owner_start && self.holds(span) {
            self.functions += 1;
        }
    }

    fn arm(&mut self, condition: &Expression<'_>, want: bool) {
        let span = condition.span();
        if let Some(text) = self.source.get(span.start as usize..span.end as usize) {
            self.conditions.push((text.to_string(), want));
        }
    }
}

impl<'a> Visit<'a> for Arms<'_> {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.enter_function(function.span);
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.enter_function(arrow.span);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if !self.holds(expression.span()) {
            return;
        }
        match expression {
            Expression::ConditionalExpression(conditional) => {
                if self.holds(conditional.consequent.span()) {
                    self.arm(&conditional.test, true);
                } else if self.holds(conditional.alternate.span()) {
                    self.arm(&conditional.test, false);
                }
            }
            Expression::LogicalExpression(logical) if self.holds(logical.right.span()) => {
                match logical.operator {
                    LogicalOperator::And => self.arm(&logical.left, true),
                    LogicalOperator::Or => self.arm(&logical.left, false),
                    LogicalOperator::Coalesce => {}
                }
            }
            _ => {}
        }
        walk::walk_expression(self, expression);
    }
}
