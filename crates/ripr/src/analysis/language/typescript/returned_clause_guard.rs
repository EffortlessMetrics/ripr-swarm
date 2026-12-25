//! A returned condition changed in one clause, where a passing assertion
//! already settles the changed result (#18936).
//!
//! `return isPlain(v) && keys(v).length > 0` edited to `return isPlain(v) ||
//! keys(v).length > 0` still returns `true` wherever it did before: for the
//! old conjunction to be `true` both clauses held, and either one is enough
//! now. When every assertion of the owner expects `true`, none of them can
//! tell the two versions apart. Dually, an old disjunction that gave `false`
//! had only false clauses.
//!
//! [`settled_result`] works that out from the text of the two expressions
//! alone. It takes the old result as given, derives the clause values it
//! forces, and evaluates the new expression with nothing but those. A clause
//! the old result does not force, or one the old expression did not have, is
//! unknown and refuses, so no input is ever evaluated and no clause is run
//! that had not run before.

use super::pure_reads::Reads;
use super::*;
use oxc_syntax::operator::{BinaryOperator, LogicalOperator, UnaryOperator};

/// The boolean both versions return whenever the old one returned it, and
/// what the two expressions read. `None` when neither boolean is settled, or
/// when both are, or the two conditions agree for every value of their
/// clauses: then the edit changes no result, and an exact assertion that pins
/// the line keeps its reading.
pub(super) fn settled_result(
    owner: &TypeScriptOwner,
    old_text: &str,
    new_text: &str,
) -> Option<(bool, Reads)> {
    let mut reads = super::pure_reads::effect_free_parameter_read(owner, old_text)?;
    reads.extend(super::pure_reads::effect_free_parameter_read(
        owner, new_text,
    )?);
    // Both expressions in one parse; the names bind nothing.
    let joined = format!("[({old_text}\n), ({new_text}\n)]");
    let (value, callees) =
        super::parse::parse_on_worker(&owner.file, &joined, |file, text, allocator| {
            let parsed = Parser::new(allocator, text, super::source_type_for(file))
                .parse_expression()
                .ok()?;
            let Expression::ArrayExpression(pair) = &parsed else {
                return None;
            };
            let [old, new] = pair.elements.as_slice() else {
                return None;
            };
            let (old, new) = (old.as_expression()?, new.as_expression()?);
            if same_condition(old, new, text)? {
                return None;
            }
            let settles = |value: bool| {
                let mut clauses = Clauses {
                    text,
                    known: Vec::new(),
                    callees: Vec::new(),
                };
                (clauses.follow_from(old, value) && clauses.value(new) == Some((value, true)))
                    .then_some(clauses.callees)
            };
            match (settles(true), settles(false)) {
                (Some(callees), None) => Some((true, callees)),
                (None, Some(callees)) => Some((false, callees)),
                _ => None,
            }
        })
        .ok()??;
    reads.boolean_callees = callees;
    Some((value, reads))
}

/// Clauses two conditions may have before their comparison is given up.
const MAX_CLAUSES: usize = 8;

/// Whether both conditions agree for every truth value of their clauses, so
/// the edit only reorders or regroups them. `None` past [`MAX_CLAUSES`].
fn same_condition(old: &Expression<'_>, new: &Expression<'_>, text: &str) -> Option<bool> {
    let mut names = Vec::new();
    clause_names(old, text, &mut names);
    clause_names(new, text, &mut names);
    (names.len() <= MAX_CLAUSES).then(|| {
        (0..1_u32 << names.len())
            .all(|row| truth(old, text, &names, row) == truth(new, text, &names, row))
    })
}

fn clause_names<'t>(expression: &Expression<'_>, text: &'t str, names: &mut Vec<&'t str>) {
    match expression {
        Expression::ParenthesizedExpression(inner) => clause_names(&inner.expression, text, names),
        Expression::BooleanLiteral(_) => {}
        Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::LogicalNot => {
            clause_names(&unary.argument, text, names);
        }
        Expression::LogicalExpression(logical) if logical.operator != LogicalOperator::Coalesce => {
            clause_names(&logical.left, text, names);
            clause_names(&logical.right, text, names);
        }
        _ => {
            let name = expression.span().source_text(text);
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
}

/// `expression` under one row of the truth table: bit `n` of `row` is the
/// value of clause `n` in `names`.
fn truth(expression: &Expression<'_>, text: &str, names: &[&str], row: u32) -> bool {
    match expression {
        Expression::ParenthesizedExpression(inner) => truth(&inner.expression, text, names, row),
        Expression::BooleanLiteral(literal) => literal.value,
        Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::LogicalNot => {
            !truth(&unary.argument, text, names, row)
        }
        Expression::LogicalExpression(logical) if logical.operator == LogicalOperator::And => {
            truth(&logical.left, text, names, row) && truth(&logical.right, text, names, row)
        }
        Expression::LogicalExpression(logical) if logical.operator == LogicalOperator::Or => {
            truth(&logical.left, text, names, row) || truth(&logical.right, text, names, row)
        }
        _ => {
            let name = expression.span().source_text(text);
            names
                .iter()
                .position(|known| *known == name)
                .is_some_and(|bit| row >> bit & 1 == 1)
        }
    }
}

/// Clause values an old result forces.
struct Clauses<'t, 'e, 'a> {
    text: &'t str,
    /// A clause, and whether it was truthy.
    known: Vec<(&'e Expression<'a>, bool)>,
    /// Called functions taken to return a boolean.
    callees: Vec<String>,
}

impl<'e, 'a> Clauses<'_, 'e, 'a> {
    /// Records what `expression` being truthy (or falsy) says about its
    /// clauses. `false` when it can never have that value.
    fn follow_from(&mut self, expression: &'e Expression<'a>, truthy: bool) -> bool {
        match expression {
            Expression::ParenthesizedExpression(inner) => {
                self.follow_from(&inner.expression, truthy)
            }
            Expression::BooleanLiteral(literal) => literal.value == truthy,
            Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::LogicalNot => {
                self.follow_from(&unary.argument, !truthy)
            }
            Expression::LogicalExpression(logical)
                if (logical.operator == LogicalOperator::And && truthy)
                    || (logical.operator == LogicalOperator::Or && !truthy) =>
            {
                self.follow_from(&logical.left, truthy) && self.follow_from(&logical.right, truthy)
            }
            _ => {
                self.known.push((expression, truthy));
                true
            }
        }
    }

    /// Whether `expression` is truthy, and whether its value is then exactly
    /// `true` or `false`. `None` when the known clauses do not say.
    fn value(&mut self, expression: &'e Expression<'a>) -> Option<(bool, bool)> {
        if let Expression::ParenthesizedExpression(inner) = expression {
            return self.value(&inner.expression);
        }
        if let Some(truthy) = self.known_as(expression) {
            return Some((truthy, self.is_boolean(expression)));
        }
        match expression {
            Expression::BooleanLiteral(literal) => Some((literal.value, true)),
            Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::LogicalNot => {
                self.value(&unary.argument)
                    .map(|(truthy, _)| (!truthy, true))
            }
            Expression::LogicalExpression(logical) => {
                let left = self.value(&logical.left)?;
                match (logical.operator, left.0) {
                    (LogicalOperator::And, true) | (LogicalOperator::Or, false) => {
                        self.value(&logical.right)
                    }
                    (LogicalOperator::And, false) | (LogicalOperator::Or, true) => Some(left),
                    (LogicalOperator::Coalesce, _) => None,
                }
            }
            _ => None,
        }
    }

    /// The truthiness of a clause the old expression had, in the same words
    /// or as a comparison of the same two operands that settles this one.
    fn known_as(&self, expression: &Expression<'a>) -> Option<bool> {
        self.known.iter().find_map(|(clause, truthy)| {
            if self.same(clause, expression) {
                return Some(*truthy);
            }
            let (Expression::BinaryExpression(old), Expression::BinaryExpression(new)) =
                (*clause, expression)
            else {
                return None;
            };
            (self.same(&old.left, &new.left) && self.same(&old.right, &new.right))
                .then(|| comparison_settles(old.operator, *truthy, new.operator))
                .flatten()
        })
    }

    fn same(&self, one: &Expression<'a>, other: &Expression<'a>) -> bool {
        one.span().source_text(self.text) == other.span().source_text(self.text)
    }

    /// Whether `expression` only ever gives `true` or `false`. A called
    /// function is taken to and listed; the caller reads its body.
    fn is_boolean(&mut self, expression: &Expression<'a>) -> bool {
        super::pure_reads::gives_a_boolean(expression, &mut self.callees)
    }
}

/// What `a <old> b` being true (or false) says about `a <new> b`. Only pairs
/// that hold for every operand type, `NaN` and `undefined` included.
fn comparison_settles(old: BinaryOperator, held: bool, new: BinaryOperator) -> Option<bool> {
    use BinaryOperator as Op;
    match (old, held, new) {
        (Op::GreaterThan, true, Op::GreaterEqualThan)
        | (Op::LessThan, true, Op::LessEqualThan)
        | (Op::StrictEquality, true, Op::Equality)
        | (Op::Inequality, true, Op::StrictInequality) => Some(true),
        (Op::GreaterEqualThan, false, Op::GreaterThan)
        | (Op::LessEqualThan, false, Op::LessThan)
        | (Op::Equality, false, Op::StrictEquality)
        | (Op::StrictInequality, false, Op::Inequality) => Some(false),
        _ => None,
    }
}
