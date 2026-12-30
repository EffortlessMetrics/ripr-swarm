//! #22004: whether an edited argument of a thrown error can throw an error of
//! its own where the old argument did not.
//!
//! A read such as `user.name` throws when `user` is missing. The old argument
//! shows whether that can happen: `user ? user.name : "?"` protects `user`,
//! and an edit to `user.name` drops the protection. An argument that read
//! `user` without asking for it, or behind a condition that says nothing about
//! `user`, gives no such sign, and the same read stays as safe as it was. So
//! does a read of a value that the code around the argument already read.

use super::*;
use oxc_ast::ast::{BinaryExpression, ConditionalExpression, LogicalExpression, MemberExpression};
use oxc_syntax::operator::{BinaryOperator, LogicalOperator, UnaryOperator};
use std::ops::BitAnd;

/// What is known about a value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Known {
    not_null: bool,
    not_undefined: bool,
    /// It has a type that `in` accepts, unless it is `null`.
    object: bool,
    /// The code asks whether it is there, in a way that is no proof.
    asked: bool,
}

impl Known {
    const PRESENT: Self = Self {
        not_null: true,
        not_undefined: true,
        object: false,
        asked: false,
    };
    const OBJECT: Self = Self {
        not_null: true,
        not_undefined: true,
        object: true,
        asked: false,
    };
    const NOT_NULL: Self = Self {
        not_null: true,
        not_undefined: false,
        object: false,
        asked: false,
    };
    const NOT_UNDEFINED: Self = Self {
        not_null: false,
        not_undefined: true,
        object: false,
        asked: false,
    };
    const NULL_OR_OBJECT: Self = Self {
        not_null: false,
        not_undefined: true,
        object: true,
        asked: false,
    };

    const ASKED: Self = Self {
        not_null: false,
        not_undefined: false,
        object: false,
        asked: true,
    };

    fn is_present(self) -> bool {
        self.not_null && self.not_undefined
    }

    fn asks(self) -> bool {
        self.asked || self.not_undefined
    }

    /// Whether both say something about the value that they have in common.
    fn overlaps(self, other: Self) -> bool {
        (self.not_null && other.not_null) || (self.asks() && other.asks())
    }

    fn is_nothing(self) -> bool {
        self == Self::default()
    }

    fn or(self, other: Self) -> Self {
        Self {
            not_null: self.not_null || other.not_null,
            not_undefined: self.not_undefined || other.not_undefined,
            object: self.object || other.object,
            asked: self.asked || other.asked,
        }
    }
}

impl BitAnd for Known {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self {
            not_null: self.not_null && other.not_null,
            not_undefined: self.not_undefined && other.not_undefined,
            object: self.object && other.object,
            asked: self.asks() && other.asks(),
        }
    }
}

/// What a guard says about the values it asks for. A guard that says nothing
/// about any value is an empty `All`.
pub(super) enum Condition {
    All(Vec<Condition>),
    Any(Vec<Condition>),
    /// The value written as this text.
    Value(String, Known),
    /// The value written as this text is falsy or missing.
    Missing(String),
}

impl Condition {
    fn about(&self, value: &str) -> Known {
        match self {
            Self::All(parts) => parts
                .iter()
                .fold(Known::default(), |known, part| known.or(part.about(value))),
            Self::Any(parts) => parts
                .iter()
                .fold(Known::OBJECT, |known, part| known & part.about(value)),
            Self::Value(text, known) if text == value => *known,
            Self::Value(..) | Self::Missing(_) => Known::default(),
        }
    }

    /// The values that can be the reason why the guard holds.
    fn missing(&self, values: &mut Vec<String>) {
        match self {
            Self::All(parts) | Self::Any(parts) => {
                parts.iter().for_each(|part| part.missing(values));
            }
            Self::Missing(value) => values.push(value.clone()),
            Self::Value(..) => {}
        }
    }
}

/// What the rest of an edited call and the code around it say about the values
/// that one argument reads.
pub(super) struct Proof {
    /// From the other arguments of the old call.
    pub(super) beside: Vec<Condition>,
    /// From the tests of the `if` statements around the throw.
    pub(super) around: Vec<Condition>,
    /// Whether a new argument of the edit has a member read or a call that its
    /// old one did not have.
    pub(super) new_reads: bool,
    /// Whether one has a new `in` that can throw.
    pub(super) new_in: bool,
}

fn about(conditions: &[Condition], value: &str) -> Known {
    conditions
        .iter()
        .fold(Known::default(), |known, condition| {
            known.or(condition.about(value))
        })
}

/// A member an argument reads.
struct MemberRead<'t> {
    text: &'t str,
    /// The value the member is read of, as [`Reads::value_text`] writes it.
    object: String,
    /// What the guards before the read say about that value.
    known: Known,
    /// The values that are missing, or may be, where the read is reached.
    missing: Vec<String>,
    /// A missing object does not throw here: `user?.name`, `this.name`.
    safe: bool,
    /// The argument always gets to this read, so its object is there.
    always: bool,
    /// Inside a function that may not run.
    deferred: bool,
}

/// The right side of an `in`, which throws for anything but an object.
struct InOperand {
    value: String,
    known: Known,
    always: bool,
    /// What it shows once it has run without an error.
    shown: Condition,
}

/// What can make an argument throw an error of its own: a call, or a member
/// read of a missing value.
pub(super) struct Reads<'t> {
    text: &'t str,
    members: Vec<MemberRead<'t>>,
    in_operands: Vec<InOperand>,
    guards: Vec<Condition>,
    functions: usize,
    /// How many optional chains hold the current place, and in how many of
    /// them it is an argument or a key, which a missing start skips.
    chains: usize,
    skippable: usize,
    /// The expression ran without an error before the code in question, so
    /// every value it reads a member of was there.
    ran: bool,
    calls: bool,
}

impl<'t> Reads<'t> {
    pub(super) fn of(expression: &Expression<'_>, text: &'t str) -> Self {
        let mut reads = Self {
            text,
            members: Vec::new(),
            in_operands: Vec::new(),
            guards: Vec::new(),
            functions: 0,
            chains: 0,
            skippable: 0,
            ran: false,
            calls: false,
        };
        reads.visit_expression(expression);
        reads
    }

    /// The values that are there once this expression has been read without an
    /// error.
    pub(super) fn values_read(self) -> impl Iterator<Item = Condition> {
        let members = self
            .members
            .into_iter()
            .filter(|read| read.always && !read.safe)
            .map(|read| Condition::Value(read.object, Known::PRESENT));
        let operands = self
            .in_operands
            .into_iter()
            .filter(|operand| operand.always)
            .map(|operand| operand.shown);
        members.chain(operands)
    }

    /// Whether this argument has a `"name" in value` that can throw and that
    /// the `old` one did not have.
    pub(super) fn asks_new_in(&self, old: &Self) -> bool {
        self.in_operands
            .iter()
            .filter(|operand| !(operand.known.is_present() && operand.known.object))
            .any(|operand| {
                !old.in_operands
                    .iter()
                    .any(|known| known.value == operand.value)
            })
    }

    /// Whether the code always gets here when the argument is read.
    fn always_here(&self) -> bool {
        self.guards.is_empty() && self.functions == 0 && self.skippable == 0
    }

    /// Whether this argument calls nothing and has no member read whose text
    /// is new. The `old` argument is searched as text, so that `user.id` for
    /// `req.user.id` is not new.
    pub(super) fn reads_only_from(&self, old: &str) -> bool {
        !self.calls && self.members.iter().all(|read| old.contains(read.text))
    }

    /// Whether the argument is reached only through an invocation that may throw
    /// before the error constructor runs (#21589). Calls inside a larger
    /// expression, such as `"no " + (await user.name)`, are left to
    /// `throws_only_as` (#22004).
    pub(super) fn may_invoke_throw(&self, expression: &Expression<'_>) -> bool {
        self.calls
            && matches!(
                unwrapped(expression),
                Expression::CallExpression(_)
                    | Expression::NewExpression(_)
                    | Expression::AwaitExpression(_)
            )
    }

    /// Whether this argument calls nothing, and no member it reads is one of a
    /// value that may be missing where the `old` argument did not throw.
    pub(super) fn throws_only_as(&self, old: &Self, proof: &Proof) -> bool {
        !self.calls
            && self.members.iter().all(|read| {
                let new = !old.members.iter().any(|known| known.text == read.text);
                (old.shows_there(read, &proof.beside) && !(new && proof.new_in))
                    || (!proof.new_reads && old.gives_no_sign(read, proof))
            })
    }

    /// Whether the value of `read` is known to be there.
    fn shows_there(&self, read: &MemberRead<'_>, beside: &[Condition]) -> bool {
        read.safe
            || read.known.or(about(beside, &read.object)).is_present()
            || self
                .members
                .iter()
                .any(|known| known.always && !known.safe && known.object == read.object)
    }

    /// Whether nothing shows that the edit dropped a guard which `read` needs.
    /// That is no proof that it is safe, so it counts only for an edit that
    /// reads no new member in any argument.
    fn gives_no_sign(&self, read: &MemberRead<'_>, proof: &Proof) -> bool {
        // The tests around the throw count only here, because `user.session` can
        // be cleared between `if (user.session.expired)` and the throw.
        let known = read
            .known
            .or(about(&proof.beside, &read.object))
            .or(about(&proof.around, &read.object));
        // `user ? user.name : team.name` to `team ? team.name : user.name`:
        // the old argument already needed one of the two.
        if known.is_present()
            || self.members.iter().any(|other| {
                read.missing.contains(&other.object) && other.missing.contains(&read.object)
            })
        {
            return true;
        }
        let mut same_object = self
            .members
            .iter()
            .filter(|known| !known.safe && known.object == read.object)
            .peekable();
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
        asked.is_nothing() || asked.overlaps(known)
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
        parts.extend(self.asked(value));
        let mut member = unwrapped(value);
        while let Some(read) = member_of(member) {
            if read.optional() {
                parts.push(self.value(read.object(), Known::PRESENT));
            }
            member = unwrapped(read.object());
        }
        Condition::All(parts)
    }

    /// The objects of an optional chain whose value was compared with something
    /// ripr does not know, or has a default: `user?.role === ADMIN`,
    /// `user?.ok ?? false`. It asks for `user`, but is no proof.
    fn asked(&self, value: &Expression<'_>) -> Vec<Condition> {
        let (mut member, has_default) = match unwrapped(value) {
            Expression::LogicalExpression(either)
                if either.operator == LogicalOperator::Coalesce =>
            {
                (unwrapped(&either.left), true)
            }
            other => (other, false),
        };
        let mut parts = Vec::new();
        if has_default {
            parts.push(self.value(member, Known::ASKED));
        }
        while let Some(read) = member_of(member) {
            if read.optional() {
                parts.push(self.value(read.object(), Known::ASKED));
            }
            member = unwrapped(read.object());
        }
        parts
    }

    /// What it says that the code at `site` is reached: the tests of the `if`
    /// statements around it.
    pub(super) fn tests_around(
        program: &oxc_ast::ast::Program<'_>,
        text: &'t str,
        site: u32,
    ) -> Vec<Condition> {
        let mut tests = TestsAround {
            text,
            site,
            known: Vec::new(),
        };
        tests.visit_program(program);
        tests.known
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
            _ if self.ran => {
                let mut parts = vec![self.single(test, holds)];
                parts.extend(Reads::of(test, self.text).values_read());
                Condition::All(parts)
            }
            _ => self.single(test, holds),
        }
    }

    /// The same for a test without `!`, `&&` and `||`.
    fn single(&self, test: &Expression<'_>, holds: bool) -> Condition {
        match unwrapped(test) {
            Expression::BinaryExpression(pair) => self.comparison(pair, holds),
            _ if holds => self.defined(test, Known::PRESENT),
            _ => Condition::Missing(self.value_text(test)),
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
                return self.defined(&pair.left, Known::OBJECT);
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
            (None, None) if equal => {
                let mut parts = self.asked(&pair.left);
                parts.extend(self.asked(&pair.right));
                return Condition::All(parts);
            }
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
                (true, "object") => self.defined(&kind.argument, Known::NULL_OR_OBJECT),
                (false, "undefined") => self.defined(&kind.argument, Known::NOT_UNDEFINED),
                (true, _) => self.defined(&kind.argument, Known::PRESENT),
                (false, _) => nothing,
            };
        }
        match (equal, constant) {
            (true, Constant::Text(_) | Constant::Other) => self.defined(value, Known::PRESENT),
            (true, Constant::Null | Constant::Undefined) => {
                Condition::Missing(self.value_text(value))
            }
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

    /// Walks an argument or a key, which an optional chain can skip.
    fn maybe_skipped(&mut self, walk: impl FnOnce(&mut Self)) {
        let outer = self.skippable;
        self.skippable += self.chains;
        walk(self);
        self.skippable = outer;
    }

    fn deferred(&mut self, walk: impl FnOnce(&mut Self)) {
        self.functions += 1;
        walk(self);
        self.functions -= 1;
    }
}

/// The member that an expression reads, also at the end of an optional chain.
fn member_of<'e, 'a>(expression: &'e Expression<'a>) -> Option<&'e MemberExpression<'a>> {
    match expression {
        Expression::ChainExpression(chain) => chain.expression.as_member_expression(),
        other => other.as_member_expression(),
    }
}

/// Collects the tests of the `if` statements around a place.
struct TestsAround<'t> {
    text: &'t str,
    site: u32,
    known: Vec<Condition>,
}

impl<'a> Visit<'a> for TestsAround<'_> {
    fn visit_if_statement(&mut self, branch: &oxc_ast::ast::IfStatement<'a>) {
        let holds = |span: oxc_span::Span| span.start <= self.site && self.site < span.end;
        let truthy = if holds(branch.consequent.span()) {
            true
        } else if branch
            .alternate
            .as_ref()
            .is_some_and(|other| holds(other.span()))
        {
            false
        } else {
            return;
        };
        let mut test = Reads::of(&branch.test, self.text);
        test.ran = true;
        self.known.push(test.condition(&branch.test, truthy));
        self.known.extend(test.values_read());
        walk::walk_if_statement(self, branch);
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
        Expression::TemplateLiteral(text) if text.expressions.is_empty() => text
            .quasis
            .first()
            .and_then(|part| part.value.cooked.as_ref())
            .map(|part| Constant::Text(part.as_str())),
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
        self.visit_expression(&call.callee);
        self.maybe_skipped(|reads| reads.visit_arguments(&call.arguments));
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
        let known = about(&self.guards, &object);
        let mut missing = Vec::new();
        self.guards
            .iter()
            .for_each(|guard| guard.missing(&mut missing));
        self.members.push(MemberRead {
            text: self.written(member.span()),
            object,
            known,
            missing,
            safe: member.optional()
                || matches!(unwrapped(member.object()), Expression::ThisExpression(_)),
            // The rest of an optional chain is skipped when its start is
            // missing.
            always: self.always_here() && !self.written(member.object().span()).contains("?."),
            deferred: self.functions > 0,
        });
        self.visit_expression(member.object());
        if let MemberExpression::ComputedMemberExpression(computed) = member {
            self.maybe_skipped(|reads| reads.visit_expression(&computed.expression));
        }
    }

    fn visit_binary_expression(&mut self, pair: &BinaryExpression<'a>) {
        if pair.operator == BinaryOperator::In {
            let value = self.value_text(&pair.right);
            self.in_operands.push(InOperand {
                known: about(&self.guards, &value),
                always: self.always_here(),
                shown: self.defined(&pair.right, Known::OBJECT),
                value,
            });
        }
        walk::walk_binary_expression(self, pair);
    }

    fn visit_chain_expression(&mut self, chain: &oxc_ast::ast::ChainExpression<'a>) {
        self.chains += 1;
        walk::walk_chain_expression(self, chain);
        self.chains -= 1;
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
            LogicalOperator::Coalesce => Condition::Missing(self.value_text(&choice.left)),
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
