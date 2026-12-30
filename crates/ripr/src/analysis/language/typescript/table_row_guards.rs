//! Which assertions of a table-test callback a guard on a row parameter
//! governs (#22013).
//!
//! `test.each([10, 20])("p", (q) => { if (q > 10) { expect(price(q)).toBe(2); } })`
//! runs its assertion for one row only, so reading the body once per row must
//! not credit it to every row. The assertions no guard governs still run for
//! every row and keep their reading:
//! `(m, w) => { if (m) repo.get(1); expect(save(1)).toBe(w); }`.
//!
//! An assertion is governed when it
//! - sits in a branch, loop body or short-circuited operand such a guard picks,
//! - follows a guard that can leave the callback (`if (q > 10) return;`),
//! - calls something itself in such a branch (`expect(q > 10 ? price(q) : 0)`), or
//! - reads a local such a branch filled with a call's result.

use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, BindingPattern, BreakStatement, CallExpression,
    ConditionalExpression, ContinueStatement, DoWhileStatement, Expression, ForStatement, Function,
    IdentifierReference, IfStatement, LogicalExpression, ReturnStatement, Statement,
    SwitchStatement, ThrowStatement, TryStatement, VariableDeclarator, WhileStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::scope::ScopeFlags;
use std::collections::HashSet;

/// `body` with every assertion a row-parameter guard governs replaced by `0`
/// (line breaks kept), and whether any other assertion is left. `None` when no
/// guard governs an assertion, or when the body does not parse.
pub(crate) struct UnguardedBody {
    pub(crate) text: String,
    pub(crate) keeps_an_assertion: bool,
}

/// Whether a guard on a row parameter governs an assertion of `body`.
pub(crate) fn row_guard_governs_an_assertion(body: &str, params: &[String]) -> bool {
    without_row_guarded_assertions(body, params, &[]).is_some()
}

pub(crate) fn without_row_guarded_assertions(
    body: &str,
    params: &[String],
    assertion_names: &[&str],
) -> Option<UnguardedBody> {
    if params.is_empty() {
        return None;
    }
    let (prefix, suffix) = if body.trim_start().starts_with('{') {
        ("async function __ripr_each_body() ", "")
    } else {
        ("async function __ripr_each_body() { return ", "; }")
    };
    let wrapped = format!("{prefix}{body}{suffix}");
    [SourceType::ts(), SourceType::tsx()]
        .into_iter()
        .find_map(|source_type| {
            let allocator = oxc_allocator::Allocator::default();
            let parsed = oxc_parser::Parser::new(&allocator, &wrapped, source_type).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut finder = GuardFinder {
                params: params.iter().map(String::as_str).collect(),
                governed: Vec::new(),
                filled: HashSet::new(),
                function_ends: Vec::new(),
                tries: 0,
            };
            finder.visit_program(&parsed.program);
            let mut assertions = AssertionFinder {
                guards: &finder,
                names: assertion_names,
                withheld: Vec::new(),
                kept: false,
            };
            assertions.visit_program(&parsed.program);
            Some((assertions.withheld, assertions.kept))
        })
        .and_then(|(withheld, keeps_an_assertion)| {
            if withheld.is_empty() {
                return None;
            }
            let mut text = wrapped.clone();
            for span in withheld.iter().rev() {
                let range = span.start as usize..span.end as usize;
                let blank: String = std::iter::once('0')
                    .chain(
                        wrapped
                            .get(range.clone())?
                            .chars()
                            .skip(1)
                            .map(|ch| if matches!(ch, '\n' | '\r') { ch } else { ' ' }),
                    )
                    .collect();
                text.replace_range(range, &blank);
            }
            let end = text.len().checked_sub(suffix.len())?;
            Some(UnguardedBody {
                text: text.get(prefix.len()..end)?.to_string(),
                keeps_an_assertion,
            })
        })
}

/// The source ranges row-parameter guards govern, and the locals they fill.
struct GuardFinder<'p> {
    params: HashSet<&'p str>,
    governed: Vec<Span>,
    filled: HashSet<String>,
    function_ends: Vec<u32>,
    tries: usize,
}

impl GuardFinder<'_> {
    fn reads_row(&self, test: &Expression<'_>) -> bool {
        let mut finder = NameFinder {
            names: &self.params,
            found: false,
        };
        finder.visit_expression(test);
        finder.found
    }

    fn governs(&self, span: Span) -> bool {
        self.governed
            .iter()
            .any(|governed| governed.start <= span.start && span.end <= governed.end)
    }

    /// The rest of the function around `guard`, which a branch that leaves it
    /// keeps from running.
    fn govern_rest(&mut self, guard: Span, leaves: LeaveFinder) {
        if (leaves.exits || leaves.throws && self.tries > 0)
            && let Some(end) = self.function_ends.last()
        {
            self.governed.push(Span::new(guard.end, *end));
        }
    }

    /// Whether `expr` calls something in a branch a row parameter picks.
    fn calls_in_a_branch(&self, expr: &Expression<'_>) -> bool {
        let mut finder = BranchCallFinder {
            guards: self,
            found: false,
        };
        finder.visit_expression(expr);
        finder.found
    }
}

impl<'a> Visit<'a> for GuardFinder<'_> {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.function_ends.push(function.span.end);
        walk::walk_function(self, function, flags);
        self.function_ends.pop();
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        self.function_ends.push(arrow.span.end);
        walk::walk_arrow_function_expression(self, arrow);
        self.function_ends.pop();
    }

    fn visit_try_statement(&mut self, stmt: &TryStatement<'a>) {
        self.tries += 1;
        walk::walk_try_statement(self, stmt);
        self.tries -= 1;
    }

    fn visit_if_statement(&mut self, stmt: &IfStatement<'a>) {
        if self.reads_row(&stmt.test) {
            let mut leaves = LeaveFinder::default();
            for branch in std::iter::once(&stmt.consequent).chain(&stmt.alternate) {
                self.governed.push(branch.span());
                leaves.visit_statement(branch);
            }
            self.govern_rest(stmt.span, leaves);
        }
        walk::walk_if_statement(self, stmt);
    }

    fn visit_switch_statement(&mut self, stmt: &SwitchStatement<'a>) {
        if self.reads_row(&stmt.discriminant)
            || stmt
                .cases
                .iter()
                .filter_map(|case| case.test.as_ref())
                .any(|test| self.reads_row(test))
        {
            let mut leaves = LeaveFinder::default();
            leaves.visit_switch_statement(stmt);
            self.governed
                .extend(stmt.cases.iter().map(|case| case.span));
            self.govern_rest(stmt.span, leaves);
        }
        walk::walk_switch_statement(self, stmt);
    }

    fn visit_while_statement(&mut self, stmt: &WhileStatement<'a>) {
        if self.reads_row(&stmt.test) {
            self.governed.push(stmt.body.span());
            let mut leaves = LeaveFinder::default();
            leaves.in_loop(|leaves| leaves.visit_statement(&stmt.body));
            self.govern_rest(stmt.span, leaves);
        }
        walk::walk_while_statement(self, stmt);
    }

    fn visit_do_while_statement(&mut self, stmt: &DoWhileStatement<'a>) {
        if self.reads_row(&stmt.test) {
            self.governed.push(stmt.body.span());
            let mut leaves = LeaveFinder::default();
            leaves.in_loop(|leaves| leaves.visit_statement(&stmt.body));
            self.govern_rest(stmt.span, leaves);
        }
        walk::walk_do_while_statement(self, stmt);
    }

    fn visit_for_statement(&mut self, stmt: &ForStatement<'a>) {
        if stmt.test.as_ref().is_some_and(|test| self.reads_row(test)) {
            self.governed.push(stmt.body.span());
            let mut leaves = LeaveFinder::default();
            leaves.in_loop(|leaves| leaves.visit_statement(&stmt.body));
            self.govern_rest(stmt.span, leaves);
        }
        walk::walk_for_statement(self, stmt);
    }

    fn visit_conditional_expression(&mut self, expr: &ConditionalExpression<'a>) {
        if self.reads_row(&expr.test) {
            self.governed.push(expr.consequent.span());
            self.governed.push(expr.alternate.span());
        }
        walk::walk_conditional_expression(self, expr);
    }

    fn visit_logical_expression(&mut self, expr: &LogicalExpression<'a>) {
        if self.reads_row(&expr.left) {
            self.governed.push(expr.right.span());
        }
        walk::walk_logical_expression(self, expr);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        walk::walk_variable_declarator(self, declarator);
        if let BindingPattern::BindingIdentifier(name) = &declarator.id
            && let Some(init) = &declarator.init
            && self.calls_in_a_branch(init)
        {
            self.filled.insert(name.name.to_string());
        }
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        walk::walk_assignment_expression(self, assignment);
        if let AssignmentTarget::AssignmentTargetIdentifier(name) = &assignment.left
            && self.calls_in_a_branch(&assignment.right)
        {
            self.filled.insert(name.name.to_string());
        }
    }
}

struct NameFinder<'n> {
    names: &'n HashSet<&'n str>,
    found: bool,
}

impl<'a> Visit<'a> for NameFinder<'_> {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.found |= self.names.contains(name.name.as_str());
    }
}

struct BranchCallFinder<'g, 'p> {
    guards: &'g GuardFinder<'p>,
    found: bool,
}

impl<'a> Visit<'a> for BranchCallFinder<'_, '_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.found |= self.guards.governs(call.span);
        walk::walk_call_expression(self, call);
    }
}

/// Whether a branch can leave the function around it. A `break` or `continue`
/// of a loop or `switch` inside the branch stays inside it; a labelled one is
/// read as leaving.
#[derive(Default)]
struct LeaveFinder {
    exits: bool,
    throws: bool,
    breakable: usize,
    loops: usize,
}

impl LeaveFinder {
    fn in_loop(&mut self, walk: impl FnOnce(&mut Self)) {
        self.breakable += 1;
        self.loops += 1;
        walk(self);
        self.breakable -= 1;
        self.loops -= 1;
    }
}

impl<'a> Visit<'a> for LeaveFinder {
    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &oxc_ast::ast::ArrowFunctionExpression<'a>) {}

    fn visit_return_statement(&mut self, _: &ReturnStatement<'a>) {
        self.exits = true;
    }

    fn visit_throw_statement(&mut self, _: &ThrowStatement<'a>) {
        self.throws = true;
    }

    fn visit_break_statement(&mut self, stmt: &BreakStatement<'a>) {
        self.exits |= stmt.label.is_some() || self.breakable == 0;
    }

    fn visit_continue_statement(&mut self, stmt: &ContinueStatement<'a>) {
        self.exits |= stmt.label.is_some() || self.loops == 0;
    }

    fn visit_switch_statement(&mut self, stmt: &SwitchStatement<'a>) {
        self.breakable += 1;
        walk::walk_switch_statement(self, stmt);
        self.breakable -= 1;
    }

    fn visit_statement(&mut self, stmt: &Statement<'a>) {
        if matches!(
            stmt,
            Statement::ForStatement(_)
                | Statement::ForInStatement(_)
                | Statement::ForOfStatement(_)
                | Statement::WhileStatement(_)
                | Statement::DoWhileStatement(_)
        ) {
            self.in_loop(|this| walk::walk_statement(this, stmt));
        } else {
            walk::walk_statement(self, stmt);
        }
    }
}

/// Sorts the assertions of a body, in source order, into withheld and kept.
struct AssertionFinder<'g, 'p> {
    guards: &'g GuardFinder<'p>,
    names: &'g [&'g str],
    withheld: Vec<Span>,
    kept: bool,
}

impl AssertionFinder<'_, '_> {
    /// Whether `expr` is a whole assertion chain (`expect(x).not.toBe(1)`,
    /// `assert.equal(a, b)`, `t.is(a, b)`, `x.should.equal(1)`), and the
    /// arguments of its innermost call.
    fn assertion<'e, 'a>(
        &self,
        expr: &'e Expression<'a>,
    ) -> Option<&'e [oxc_ast::ast::Argument<'a>]> {
        let mut expr = expr;
        let mut arguments: &[oxc_ast::ast::Argument<'a>] = &[];
        loop {
            match expr.get_inner_expression() {
                Expression::CallExpression(call) => {
                    arguments = &call.arguments;
                    expr = &call.callee;
                }
                Expression::StaticMemberExpression(member) => {
                    if member.property.name == "should" {
                        return Some(arguments);
                    }
                    expr = &member.object;
                }
                Expression::ComputedMemberExpression(member) => expr = &member.object,
                Expression::Identifier(root) => {
                    let name = root.name.as_str();
                    return (matches!(name, "expect" | "assert" | "should" | "chai" | "t")
                        || self.names.contains(&name))
                    .then_some(arguments);
                }
                _ => return None,
            }
        }
    }

    fn reads_a_filled_local(&self, arguments: &[oxc_ast::ast::Argument<'_>]) -> bool {
        arguments
            .iter()
            .filter_map(|argument| argument.as_expression())
            .any(|argument| {
                let argument = match argument.get_inner_expression() {
                    Expression::AwaitExpression(awaited) => &awaited.argument,
                    other => other,
                };
                match argument.get_inner_expression() {
                    Expression::Identifier(name) => self.guards.filled.contains(name.name.as_str()),
                    other => super::owners::member_root_name(other)
                        .is_some_and(|name| self.guards.filled.contains(name)),
                }
            })
    }
}

impl<'a> Visit<'a> for AssertionFinder<'_, '_> {
    fn visit_expression(&mut self, expr: &Expression<'a>) {
        if matches!(
            expr,
            Expression::CallExpression(_) | Expression::StaticMemberExpression(_)
        ) && let Some(arguments) = self.assertion(expr)
        {
            let span = expr.span();
            if self.guards.governs(span)
                || self.guards.calls_in_a_branch(expr)
                || self.reads_a_filled_local(arguments)
            {
                self.withheld.push(span);
                return;
            }
            self.kept = true;
        }
        walk::walk_expression(self, expr);
    }
}

#[cfg(test)]
mod tests;
