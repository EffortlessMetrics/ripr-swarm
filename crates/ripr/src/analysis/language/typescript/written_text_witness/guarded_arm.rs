//! Text written in an arm whose condition the edit turns off (#21009).
//!
//! ```js
//! if (opts.httpOnly) {   // changed to !opts.httpOnly, or to false
//!   str += "; HttpOnly";
//! }
//! ```
//!
//! With `false` the arm never runs, so nothing writes its text: an expected
//! value that holds `; HttpOnly` fails. The same holds for `true` and the
//! text of the `else` arm.
//!
//! A negated condition decides the opposite when it reads the same state in
//! both versions, so the version that wrote the text the test expects is the
//! only one that does. The same holds for a `case` label replaced by another
//! one. The code before the condition is unchanged, but an earlier decision
//! must not have changed what it reads: a condition in a loop or a nested
//! function, an owner the module calls itself, and a module that keeps state
//! between calls give no text.

use super::*;
use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, CallExpression, IfStatement,
    ImportDeclarationSpecifier, Program, RegExpFlags, RegExpLiteral, SimpleAssignmentTarget,
    SwitchStatement, UnaryExpression, UnaryOperator, UpdateExpression, VariableDeclaration,
    VariableDeclarationKind,
};

/// Methods that change their receiver or first argument, or move it on.
const CHANGING_METHODS: [&str; 15] = [
    "add",
    "assign",
    "clear",
    "copyWithin",
    "defineProperty",
    "delete",
    "fill",
    "next",
    "pop",
    "push",
    "reverse",
    "set",
    "shift",
    "splice",
    "unshift",
];

/// The changed line in the new source: its trimmed text's offsets, and the
/// trimmed old text.
pub(super) struct Line<'t> {
    pub(super) source: &'t str,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) old: &'t str,
}

impl<'t> Line<'t> {
    /// The old and the new text at `span`, when the edit changed only that
    /// part of the line.
    fn replaced(&self, span: oxc_span::Span) -> Option<(&'t str, &'t str)> {
        let (from, to) = (span.start as usize, span.end as usize);
        if from < self.start || to > self.end {
            return None;
        }
        let was = self
            .old
            .strip_prefix(&self.source[self.start..from])?
            .strip_suffix(&self.source[to..self.end])?;
        let now = &self.source[from..to];
        (was != now).then_some((was, now))
    }
}

/// The spans of the arms that exactly one version of the line can run.
pub(super) fn switched_arms(
    program: &Program<'_>,
    line: &Line<'_>,
    owner: &str,
) -> Vec<oxc_span::Span> {
    let mut arms = Arms {
        line,
        owner,
        imported: imported_names(program),
        functions: 0,
        loops: 0,
        dead: Vec::new(),
        opposite: Vec::new(),
        state: false,
    };
    arms.visit_program(program);
    if !arms.state {
        arms.dead.append(&mut arms.opposite);
    }
    arms.dead
}

struct Arms<'t> {
    line: &'t Line<'t>,
    owner: &'t str,
    imported: Vec<String>,
    functions: usize,
    loops: usize,
    /// Arms one version never runs.
    dead: Vec<oxc_span::Span>,
    /// Arms the versions decide the opposite way on the same state.
    opposite: Vec<oxc_span::Span>,
    /// An earlier decision may change what a later one reads: the module
    /// keeps state, or calls the owner itself.
    state: bool,
}

fn imported_names(program: &Program<'_>) -> Vec<String> {
    program
        .body
        .iter()
        .filter_map(|statement| match statement {
            Statement::ImportDeclaration(import) => import.specifiers.as_ref(),
            _ => None,
        })
        .flatten()
        .map(|specifier| match specifier {
            ImportDeclarationSpecifier::ImportSpecifier(one) => one.local.name.to_string(),
            ImportDeclarationSpecifier::ImportDefaultSpecifier(one) => one.local.name.to_string(),
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(one) => one.local.name.to_string(),
        })
        .collect()
}

fn is_loop(kind: &AstKind<'_>) -> bool {
    matches!(
        kind,
        AstKind::ForStatement(_)
            | AstKind::ForInStatement(_)
            | AstKind::ForOfStatement(_)
            | AstKind::WhileStatement(_)
            | AstKind::DoWhileStatement(_)
    )
}

fn is_function(kind: &AstKind<'_>) -> bool {
    matches!(
        kind,
        AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
    )
}

impl Arms<'_> {
    fn decided_once(&self) -> bool {
        self.functions == 1 && self.loops == 0
    }

    fn read_if(&mut self, branch: &IfStatement<'_>) {
        let Some((was, now)) = self.line.replaced(branch.test.span()) else {
            return;
        };
        let off = |constant: &str| was == constant || now == constant;
        if off("false") {
            self.dead.push(branch.consequent.span());
        }
        let alternate = branch.alternate.as_ref().map(|arm| arm.span());
        if off("true") {
            self.dead.extend(alternate);
        }
        if self.decided_once()
            && !self.calls_an_import(now)
            && (negates(was, now) || negates_comparison(&branch.test, self.line.source, was))
        {
            self.opposite.push(branch.consequent.span());
            self.opposite.extend(alternate);
        }
    }

    /// An imported function may keep state of its own.
    fn calls_an_import(&self, condition: &str) -> bool {
        condition.contains('(')
            && condition
                .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
                .any(|word| self.imported.iter().any(|name| name == word))
    }

    fn read_switch(&mut self, switch: &SwitchStatement<'_>) {
        for (index, case) in switch.cases.iter().enumerate() {
            let Some(Expression::StringLiteral(label)) = &case.test else {
                continue;
            };
            let Some((was, now)) = self.line.replaced(label.span) else {
                continue;
            };
            // Another case that runs on into this one also enters the arm.
            let entered_only_here = index
                .checked_sub(1)
                .and_then(|before| switch.cases.get(before))
                .is_none_or(|before| before.consequent.last().is_some_and(leaves));
            if entered_only_here
                && plain_string(was).is_some_and(|was| plain_string(now) != Some(was))
                && plain_string(now).is_some()
                && let (Some(first), Some(last)) = (case.consequent.first(), case.consequent.last())
            {
                self.opposite
                    .push(oxc_span::Span::new(first.span().start, last.span().end));
            }
        }
    }
}

impl<'a> Visit<'a> for Arms<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        self.functions += usize::from(is_function(&kind));
        self.loops += usize::from(is_loop(&kind));
        match kind {
            AstKind::IfStatement(branch) => self.read_if(branch),
            AstKind::SwitchStatement(switch) if self.decided_once() => self.read_switch(switch),
            _ => {}
        }
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        self.functions -= usize::from(is_function(&kind));
        self.loops -= usize::from(is_loop(&kind));
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.state |= match call.callee.get_inner_expression() {
            Expression::Identifier(callee) => callee.name == self.owner,
            Expression::StaticMemberExpression(member) => {
                let method = member.property.name.as_str();
                method == self.owner || CHANGING_METHODS.contains(&method)
            }
            _ => false,
        };
        oxc_ast_visit::walk::walk_call_expression(self, call);
    }

    fn visit_assignment_expression(&mut self, assign: &AssignmentExpression<'a>) {
        self.state |= !matches!(assign.left, AssignmentTarget::AssignmentTargetIdentifier(_));
        oxc_ast_visit::walk::walk_assignment_expression(self, assign);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        self.state |= !matches!(
            update.argument,
            SimpleAssignmentTarget::AssignmentTargetIdentifier(_)
        );
        oxc_ast_visit::walk::walk_update_expression(self, update);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        self.state |= unary.operator == UnaryOperator::Delete;
        oxc_ast_visit::walk::walk_unary_expression(self, unary);
    }

    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        self.state |= self.functions == 0 && declaration.kind != VariableDeclarationKind::Const;
        oxc_ast_visit::walk::walk_variable_declaration(self, declaration);
    }

    /// A shared `/g` or `/y` pattern remembers where its last match ended.
    fn visit_reg_exp_literal(&mut self, pattern: &RegExpLiteral<'a>) {
        self.state |= self.functions == 0
            && pattern
                .regex
                .flags
                .intersects(RegExpFlags::G | RegExpFlags::Y);
    }
}

/// `x` against `!x` or `!(x)`, in either order.
fn negates(was: &str, now: &str) -> bool {
    let negation = |text: &str, of: &str| {
        text.strip_prefix('!').is_some_and(|rest| {
            // `!a && b` negates only its first operand.
            (rest == of && is_one_operand(of))
                || rest
                    .strip_prefix('(')
                    .and_then(|rest| rest.strip_suffix(')'))
                    == Some(of)
        })
    };
    negation(was, now) || negation(now, was)
}

/// A name, member path or one call of one: `!` in front of it negates all of
/// it.
fn is_one_operand(text: &str) -> bool {
    let masked = ts_mask_literals_and_comments(text);
    let mut depth = 0usize;
    for c in masked.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => {
                let Some(outer) = depth.checked_sub(1) else {
                    return false;
                };
                depth = outer;
            }
            _ if depth > 0 => {}
            c if c.is_alphanumeric() || matches!(c, '_' | '$' | '.') => {}
            _ => return false,
        }
    }
    depth == 0 && !masked.is_empty()
}

/// `a === b` against `a !== b` (or `==` against `!=`), in either order.
fn negates_comparison(test: &Expression<'_>, source: &str, was: &str) -> bool {
    use oxc_ast::ast::BinaryOperator as Op;
    let Expression::BinaryExpression(comparison) = test else {
        return false;
    };
    let opposite = match comparison.operator {
        Op::StrictEquality => "!==",
        Op::StrictInequality => "===",
        Op::Equality => "!=",
        Op::Inequality => "==",
        _ => return false,
    };
    let side = |span: oxc_span::Span| source.get(span.start as usize..span.end as usize);
    let (Some(left), Some(right)) = (side(comparison.left.span()), side(comparison.right.span()))
    else {
        return false;
    };
    was.strip_prefix(left)
        .and_then(|rest| rest.strip_suffix(right))
        .is_some_and(|operator| operator.trim() == opposite)
}

/// The text of a quoted string without escapes.
fn plain_string(literal: &str) -> Option<&str> {
    let quote = literal.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let text = literal.strip_prefix(quote)?.strip_suffix(quote)?;
    (!text.contains([quote, '\\'])).then_some(text)
}

/// Control never runs past this statement into the next case.
fn leaves(statement: &Statement<'_>) -> bool {
    match statement {
        Statement::BreakStatement(_)
        | Statement::ReturnStatement(_)
        | Statement::ThrowStatement(_) => true,
        Statement::BlockStatement(block) => block.body.last().is_some_and(leaves),
        _ => false,
    }
}
