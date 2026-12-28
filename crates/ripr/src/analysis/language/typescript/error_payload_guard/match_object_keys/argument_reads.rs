//! #22004: whether an edited argument of a thrown error can throw an error of
//! its own where the old argument did not.
//!
//! A read such as `user.name` throws when `user` is missing. The old argument
//! shows whether that can happen: `user ? user.name : "?"` protects `user`,
//! and an edit to `user.name` drops the protection. An argument that read
//! `user` without asking for it, or behind a condition that says nothing about
//! `user`, gives no such sign, and the same read stays as safe as it was.

use super::*;
use oxc_ast::ast::{BinaryExpression, ConditionalExpression, LogicalExpression, MemberExpression};
use oxc_syntax::operator::{BinaryOperator, LogicalOperator, UnaryOperator};
use std::ops::BitAnd;

/// What is known about a value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Known {
    not_null: bool,
    not_undefined: bool,
}

impl Known {
    const PRESENT: Self = Self {
        not_null: true,
        not_undefined: true,
    };
    const NOT_NULL: Self = Self {
        not_null: true,
        not_undefined: false,
    };
    const NOT_UNDEFINED: Self = Self {
        not_null: false,
        not_undefined: true,
    };

    fn is_nothing(self) -> bool {
        self == Self::default()
    }

    fn or(self, other: Self) -> Self {
        Self {
            not_null: self.not_null || other.not_null,
            not_undefined: self.not_undefined || other.not_undefined,
        }
    }
}

impl BitAnd for Known {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self {
            not_null: self.not_null && other.not_null,
            not_undefined: self.not_undefined && other.not_undefined,
        }
    }
}

/// What a guard says about the values it asks for. A guard that says nothing
/// about any value is an empty `All`.
enum Condition {
    All(Vec<Condition>),
    Any(Vec<Condition>),
    /// The value written as this text.
    Value(String, Known),
}

impl Condition {
    fn about(&self, value: &str) -> Known {
        match self {
            Self::All(parts) => parts
                .iter()
                .fold(Known::default(), |known, part| known.or(part.about(value))),
            Self::Any(parts) => parts
                .iter()
                .fold(Known::PRESENT, |known, part| known & part.about(value)),
            Self::Value(text, known) if text == value => *known,
            Self::Value(..) => Known::default(),
        }
    }
}

/// A member an argument reads.
struct MemberRead<'t> {
    text: &'t str,
    /// The value the member is read of, as [`Reads::value_text`] writes it.
    object: String,
    /// What the guards before the read say about that value.
    known: Known,
    /// A missing object does not throw here: `user?.name`, `this.name`.
    safe: bool,
    /// The argument always gets to this read, so its object is there.
    always: bool,
    /// Inside a function that may not run.
    deferred: bool,
}

/// What can make an argument throw an error of its own: a call, or a member
/// read of a missing value.
pub(super) struct Reads<'t> {
    text: &'t str,
    members: Vec<MemberRead<'t>>,
    guards: Vec<Condition>,
    functions: usize,
    calls: bool,
}

impl<'t> Reads<'t> {
    pub(super) fn of(expression: &Expression<'_>, text: &'t str) -> Self {
        let mut reads = Self {
            text,
            members: Vec::new(),
            guards: Vec::new(),
            functions: 0,
            calls: false,
        };
        reads.visit_expression(expression);
        reads
    }

    /// Whether this argument calls nothing, and no member it reads is one of a
    /// value that may be missing where the `old` argument did not throw.
    pub(super) fn throws_only_as(&self, old: &Self) -> bool {
        !self.calls && self.members.iter().all(|read| old.shows_safe(read))
    }

    fn shows_safe(&self, read: &MemberRead<'_>) -> bool {
        if read.safe || read.known == Known::PRESENT {
            return true;
        }
        let mut same_object = self
            .members
            .iter()
            .filter(|known| !known.safe && known.object == read.object)
            .peekable();
        if !self.members.iter().any(|known| known.text == read.text) {
            // A read the old argument did not have.
            return same_object.any(|known| known.always);
        }
        if read.deferred || same_object.peek().is_none() {
            return true;
        }
        // What the old argument asked for before each read of this object.
        let asked = same_object.fold(Known::PRESENT, |asked, known| {
            if known.deferred {
                asked
            } else {
                asked & known.known
            }
        });
        asked.is_nothing() || !(asked & read.known).is_nothing()
    }

    fn written(&self, span: oxc_span::Span) -> &'t str {
        self.text
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default()
    }

    /// The text of a value without spaces, brackets and casts around it.
    /// `user?.name` is there exactly when `user.name` is.
    fn value_text(&self, value: &Expression<'_>) -> String {
        self.written(unwrapped(value).span())
            .split_whitespace()
            .collect::<String>()
            .replace("?.[", "[")
            .replace("?.", ".")
    }

    fn value(&self, value: &Expression<'_>, known: Known) -> Condition {
        Condition::Value(self.value_text(value), known)
    }

    /// `known` about a value that is not `undefined`, so every object of an
    /// optional chain is there.
    fn defined(&self, value: &Expression<'_>, known: Known) -> Condition {
        let mut parts = vec![self.value(value, known)];
        let mut member = match unwrapped(value) {
            Expression::ChainExpression(chain) => chain.expression.as_member_expression(),
            _ => None,
        };
        while let Some(read) = member {
            if read.optional() {
                parts.push(self.value(read.object(), Known::PRESENT));
            }
            member = unwrapped(read.object()).as_member_expression();
        }
        Condition::All(parts)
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
            Expression::BinaryExpression(pair) => self.comparison(pair, holds),
            _ if holds => self.defined(test, Known::PRESENT),
            _ => Condition::All(Vec::new()),
        }
    }

    fn comparison(&self, pair: &BinaryExpression<'_>, holds: bool) -> Condition {
        let nothing = Condition::All(Vec::new());
        let (equal, strict) = match pair.operator {
            BinaryOperator::Equality => (holds, false),
            BinaryOperator::StrictEquality => (holds, true),
            BinaryOperator::Inequality => (!holds, false),
            BinaryOperator::StrictInequality => (!holds, true),
            BinaryOperator::Instanceof if holds => {
                return self.defined(&pair.left, Known::PRESENT);
            }
            // `undefined > 1` is false, but `null >= 0` is true.
            BinaryOperator::GreaterThan
            | BinaryOperator::GreaterEqualThan
            | BinaryOperator::LessThan
            | BinaryOperator::LessEqualThan
                if holds =>
            {
                return Condition::All(vec![
                    self.defined(&pair.left, Known::NOT_UNDEFINED),
                    self.defined(&pair.right, Known::NOT_UNDEFINED),
                ]);
            }
            _ => return nothing,
        };
        let (value, constant) = match (constant(&pair.left), constant(&pair.right)) {
            (_, Some(constant)) => (&pair.left, constant),
            (Some(constant), None) => (&pair.right, constant),
            (None, None) => return nothing,
        };
        if let Expression::UnaryExpression(kind) = unwrapped(value)
            && kind.operator == UnaryOperator::Typeof
        {
            let Constant::Text(name) = constant else {
                return nothing;
            };
            return match (equal, name) {
                (true, "undefined") => nothing,
                (true, "object") | (false, "undefined") => {
                    self.defined(&kind.argument, Known::NOT_UNDEFINED)
                }
                (true, _) => self.defined(&kind.argument, Known::PRESENT),
                (false, _) => nothing,
            };
        }
        match (equal, constant) {
            (true, Constant::Text(_) | Constant::Other) => self.defined(value, Known::PRESENT),
            (false, Constant::Null) if strict => self.value(value, Known::NOT_NULL),
            (false, Constant::Undefined) if strict => self.defined(value, Known::NOT_UNDEFINED),
            (false, Constant::Null | Constant::Undefined) => self.defined(value, Known::PRESENT),
            _ => nothing,
        }
    }

    fn behind(&mut self, guard: Condition, walk: impl FnOnce(&mut Self)) {
        self.guards.push(guard);
        walk(self);
        self.guards.pop();
    }

    fn deferred(&mut self, walk: impl FnOnce(&mut Self)) {
        self.functions += 1;
        walk(self);
        self.functions -= 1;
    }
}

/// An expression without the brackets and type casts around it.
fn unwrapped<'e, 'a>(expression: &'e Expression<'a>) -> &'e Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => unwrapped(&inner.expression),
        Expression::TSNonNullExpression(inner) => unwrapped(&inner.expression),
        Expression::TSAsExpression(inner) => unwrapped(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => unwrapped(&inner.expression),
        other => other,
    }
}

#[derive(Clone, Copy)]
enum Constant<'e> {
    Null,
    Undefined,
    Text(&'e str),
    /// A number or a boolean.
    Other,
}

fn constant<'e>(expression: &'e Expression<'_>) -> Option<Constant<'e>> {
    match unwrapped(expression) {
        Expression::NullLiteral(_) => Some(Constant::Null),
        Expression::Identifier(name) if name.name == "undefined" => Some(Constant::Undefined),
        Expression::StringLiteral(text) => Some(Constant::Text(text.value.as_str())),
        Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::BooleanLiteral(_) => Some(Constant::Other),
        Expression::UnaryExpression(minus) if minus.operator == UnaryOperator::UnaryNegation => {
            constant(&minus.argument).map(|_| Constant::Other)
        }
        _ => None,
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
        let object = self.value_text(member.object());
        let known = self.guards.iter().fold(Known::default(), |known, guard| {
            known.or(guard.about(&object))
        });
        self.members.push(MemberRead {
            text: self.written(member.span()),
            object,
            known,
            safe: member.optional()
                || matches!(unwrapped(member.object()), Expression::ThisExpression(_)),
            // The rest of an optional chain is skipped when its start is
            // missing.
            always: self.guards.is_empty()
                && self.functions == 0
                && !self.written(member.object().span()).contains("?."),
            deferred: self.functions > 0,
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
            LogicalOperator::Coalesce => Condition::All(Vec::new()),
        };
        self.behind(guard, |reads| reads.visit_expression(&choice.right));
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.deferred(|reads| walk::walk_function(reads, function, flags));
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.deferred(|reads| walk::walk_arrow_function_expression(reads, arrow));
    }
}
