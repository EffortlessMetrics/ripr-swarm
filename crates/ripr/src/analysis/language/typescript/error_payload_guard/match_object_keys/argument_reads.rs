//! #22004: whether an edited argument of a thrown error can throw an error of
//! its own where the old argument did not.
//!
//! A read such as `user.name` throws when `user` is missing. The edited
//! argument may keep a read of the old one when it stands behind guards that
//! say at least as much as the old guards did: `user && user.ok ? user.name`
//! for `user ? user.name`, but not `user.name` alone. A read of a value that the
//! edited argument itself finds to be there is safe too.

use super::*;
use oxc_ast::ast::{ConditionalExpression, LogicalExpression, MemberExpression};
use oxc_syntax::operator::{BinaryOperator, LogicalOperator, UnaryOperator};

/// A guard with more alternatives than this counts as saying nothing, so that
/// a long condition cannot make the comparison slow.
const MAX_ALTERNATIVES: usize = 8;

/// What a guard says about the values it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Condition {
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Fact(Fact, String),
}

/// One statement about an expression, kept as its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fact {
    /// It is truthy or not nullish. `user` and `user != null` say the same
    /// about a value that a member is read of.
    Present,
    Absent,
    /// Compared with a literal. Another literal counts as the same guard:
    /// ripr cannot tell what `n > 100` says about an object that `n > 10`
    /// protected.
    Above,
    Below,
    Equal,
    Unequal,
    /// Inside a function that may not run.
    Called,
}

impl Fact {
    fn opposite(self) -> Self {
        match self {
            Self::Present => Self::Absent,
            Self::Absent => Self::Present,
            Self::Above => Self::Below,
            Self::Below => Self::Above,
            Self::Equal => Self::Unequal,
            Self::Unequal => Self::Equal,
            Self::Called => Self::Called,
        }
    }

    /// The fact with its two sides exchanged: `1 < n` is `n > 1`.
    fn mirrored(self) -> Self {
        match self {
            Self::Above => Self::Below,
            Self::Below => Self::Above,
            other => other,
        }
    }
}

/// Whether `goal` holds wherever all of `known` do.
fn follows(goal: &Condition, known: &[Condition]) -> bool {
    let mut facts = Vec::new();
    let mut choices = Vec::new();
    let mut open: Vec<&Condition> = known.iter().collect();
    while let Some(next) = open.pop() {
        match next {
            Condition::All(parts) => open.extend(parts),
            Condition::Any(parts) => choices.push(parts),
            Condition::Fact(fact, text) => facts.push((*fact, text.as_str())),
        }
    }
    let alternatives: usize = choices.iter().map(|parts| parts.len()).sum();
    if alternatives > MAX_ALTERNATIVES {
        choices.clear();
    }
    let Some(choice) = choices.pop() else {
        return holds(goal, &facts);
    };
    choice.iter().all(|part| {
        let mut rest: Vec<Condition> = facts
            .iter()
            .map(|(fact, text)| Condition::Fact(*fact, (*text).to_string()))
            .collect();
        rest.extend(choices.iter().map(|parts| Condition::Any((*parts).clone())));
        rest.push(part.clone());
        follows(goal, &rest)
    })
}

fn holds(goal: &Condition, facts: &[(Fact, &str)]) -> bool {
    match goal {
        Condition::All(parts) => parts.iter().all(|part| holds(part, facts)),
        Condition::Any(parts) => parts.iter().any(|part| holds(part, facts)),
        Condition::Fact(fact, text) => facts.contains(&(*fact, text.as_str())),
    }
}

/// A member an argument reads, and what must hold for it to get there: `user`
/// for the read in `user ? user.name : "?"`.
struct MemberRead<'t> {
    text: &'t str,
    /// `user?.name` gives `undefined` for a missing `user`.
    optional: bool,
    /// The value the member is read of is there.
    object_is_present: Condition,
    guards: Vec<Condition>,
}

/// What can make an argument throw an error of its own: a call, or a member
/// read of a missing value.
pub(super) struct Reads<'t> {
    text: &'t str,
    members: Vec<MemberRead<'t>>,
    guards: Vec<Condition>,
    calls: bool,
}

impl<'t> Reads<'t> {
    pub(super) fn of(expression: &Expression<'_>, text: &'t str) -> Self {
        let mut reads = Self {
            text,
            members: Vec::new(),
            guards: Vec::new(),
            calls: false,
        };
        reads.visit_expression(expression);
        reads
    }

    /// Whether this argument calls nothing and reads each member only of a
    /// value that is there, or where the `old` one read it too.
    pub(super) fn throws_only_as(&self, old: &Self) -> bool {
        !self.calls
            && self.members.iter().all(|read| {
                read.optional || follows(&read.object_is_present, &read.guards) || old.covers(read)
            })
    }

    fn covers(&self, read: &MemberRead<'_>) -> bool {
        self.members.iter().any(|known| {
            known.text == read.text
                && known
                    .guards
                    .iter()
                    .all(|guard| follows(guard, &read.guards))
        })
    }

    fn written(&self, span: oxc_span::Span) -> &'t str {
        self.text
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default()
    }

    fn fact(&self, fact: Fact, expression: &Expression<'_>) -> Condition {
        let mut text: String = self
            .written(unwrapped(expression).span())
            .split_whitespace()
            .collect();
        if matches!(fact, Fact::Present | Fact::Absent) {
            // `user?.name` is there exactly when `user.name` is.
            text = text.replace("?.[", "[").replace("?.", ".");
        }
        Condition::Fact(fact, text)
    }

    /// What it says that `test` is truthy (`holds`) or falsy.
    fn condition(&self, test: &Expression<'_>, holds: bool) -> Condition {
        match unwrapped(test) {
            Expression::UnaryExpression(not) if not.operator == UnaryOperator::LogicalNot => {
                self.condition(&not.argument, !holds)
            }
            Expression::LogicalExpression(both) if both.operator != LogicalOperator::Coalesce => {
                let parts = vec![
                    self.condition(&both.left, holds),
                    self.condition(&both.right, holds),
                ];
                if holds == (both.operator == LogicalOperator::And) {
                    Condition::All(parts)
                } else {
                    Condition::Any(parts)
                }
            }
            Expression::BinaryExpression(pair) => self
                .comparison(pair.operator, &pair.left, &pair.right, holds)
                .unwrap_or_else(|| self.presence(test, holds)),
            _ => self.presence(test, holds),
        }
    }

    fn presence(&self, value: &Expression<'_>, present: bool) -> Condition {
        if present {
            let mut parts = self.chain_objects(value);
            parts.push(self.fact(Fact::Present, value));
            Condition::All(parts)
        } else {
            self.fact(Fact::Absent, value)
        }
    }

    /// The objects that must be there for an optional chain to have a value.
    fn chain_objects(&self, value: &Expression<'_>) -> Vec<Condition> {
        let mut objects = Vec::new();
        let mut member = match unwrapped(value) {
            Expression::ChainExpression(chain) => chain.expression.as_member_expression(),
            _ => None,
        };
        while let Some(read) = member {
            if read.optional() {
                objects.push(self.fact(Fact::Present, read.object()));
            }
            member = read.object().as_member_expression();
        }
        objects
    }

    /// A comparison of a value with a literal, `null` or `undefined`.
    fn comparison(
        &self,
        operator: BinaryOperator,
        left: &Expression<'_>,
        right: &Expression<'_>,
        holds: bool,
    ) -> Option<Condition> {
        let fact = match operator {
            BinaryOperator::Equality | BinaryOperator::StrictEquality => Fact::Equal,
            BinaryOperator::Inequality | BinaryOperator::StrictInequality => Fact::Unequal,
            BinaryOperator::GreaterThan | BinaryOperator::GreaterEqualThan => Fact::Above,
            BinaryOperator::LessThan | BinaryOperator::LessEqualThan => Fact::Below,
            _ => return None,
        };
        let (value, literal, fact) = if is_constant(right) {
            (left, right, fact)
        } else if is_constant(left) {
            (right, left, fact.mirrored())
        } else {
            return None;
        };
        let fact = if holds { fact } else { fact.opposite() };
        if is_nullish(literal) {
            return match fact {
                Fact::Equal => Some(self.presence(value, false)),
                Fact::Unequal => Some(self.presence(value, true)),
                _ => None,
            };
        }
        // A missing value equals no literal and is above and below none.
        let mut parts = if fact == Fact::Equal {
            vec![self.presence(value, true)]
        } else if holds && matches!(fact, Fact::Above | Fact::Below) {
            self.chain_objects(value)
        } else {
            Vec::new()
        };
        parts.push(self.fact(fact, value));
        Some(Condition::All(parts))
    }

    fn behind(&mut self, guard: Condition, walk: impl FnOnce(&mut Self)) {
        self.guards.push(guard);
        walk(self);
        self.guards.pop();
    }
}

fn unwrapped<'e, 'a>(expression: &'e Expression<'a>) -> &'e Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => unwrapped(&inner.expression),
        other => other,
    }
}

fn is_nullish(expression: &Expression<'_>) -> bool {
    match unwrapped(expression) {
        Expression::NullLiteral(_) => true,
        Expression::Identifier(name) => name.name == "undefined",
        _ => false,
    }
}

fn is_constant(expression: &Expression<'_>) -> bool {
    match unwrapped(expression) {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::BooleanLiteral(_) => true,
        Expression::TemplateLiteral(text) => text.expressions.is_empty(),
        Expression::UnaryExpression(minus) => {
            minus.operator == UnaryOperator::UnaryNegation && is_constant(&minus.argument)
        }
        other => is_nullish(other),
    }
}

impl<'a> Visit<'a> for Reads<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let safe =
            matches!(&call.callee, Expression::Identifier(callee) if callee.name == "String");
        self.calls |= !safe;
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.calls = true;
        walk::walk_new_expression(self, new);
    }

    fn visit_await_expression(&mut self, wait: &oxc_ast::ast::AwaitExpression<'a>) {
        self.calls = true;
        walk::walk_await_expression(self, wait);
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        self.members.push(MemberRead {
            text: self.written(member.span()),
            optional: member.optional(),
            object_is_present: self.fact(Fact::Present, member.object()),
            guards: self.guards.clone(),
        });
        walk::walk_member_expression(self, member);
    }

    fn visit_conditional_expression(&mut self, choice: &ConditionalExpression<'a>) {
        self.visit_expression(&choice.test);
        self.behind(self.condition(&choice.test, true), |reads| {
            reads.visit_expression(&choice.consequent);
        });
        self.behind(self.condition(&choice.test, false), |reads| {
            reads.visit_expression(&choice.alternate);
        });
    }

    fn visit_logical_expression(&mut self, choice: &LogicalExpression<'a>) {
        self.visit_expression(&choice.left);
        let guard = match choice.operator {
            LogicalOperator::And => self.condition(&choice.left, true),
            LogicalOperator::Or => self.condition(&choice.left, false),
            LogicalOperator::Coalesce => self.presence(&choice.left, false),
        };
        self.behind(guard, |reads| reads.visit_expression(&choice.right));
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.behind(Condition::Fact(Fact::Called, String::new()), |reads| {
            walk::walk_function(reads, function, flags);
        });
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.behind(Condition::Fact(Fact::Called, String::new()), |reads| {
            walk::walk_arrow_function_expression(reads, arrow);
        });
    }
}
