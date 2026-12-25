//! Runs a function, or a test that calls it, on literal inputs.
//!
//! The language is what everyday functions over integers, texts, lists, maps,
//! `Option`, `Result` and plain structs use. A value carries what the program
//! can observe and nothing else, so a reference and the value it points to are
//! the same. A function may call others of its own file and read constants
//! there. Whatever this file does not name, a panic and an overflow included,
//! gives no answer.

use super::nearby::one_changed;
use super::scope::{Scope, attributes_are_inert};
use super::value::{
    MAX_LENGTH, Record, Type, Value, arithmetic, collected, compact, enter, integer, literal,
    looked_up, mapped, plain_method, short, sorted,
};
use crate::analysis::classify::owner_value_sink::parse_expression;
use ra_ap_syntax::{
    AstNode,
    ast::{
        self, ArithOp, BinaryOp, CmpOp, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams,
        HasLoopBody, HasName, LogicOp, RangeItem, RangeOp, UnaryOp,
    },
};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::BTreeSet;

/// Deeper syntax than this, counted through calls, is left unread.
const MAX_DEPTH: usize = 64;
/// The most expressions one run evaluates.
const MAX_STEPS: usize = 20_000;
/// The most inputs tried to tell two versions apart.
const MAX_INPUTS: usize = 512;

/// How a function takes the value it is called on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Receiver {
    None,
    /// `self` or `&self`
    Read,
    /// `&mut self`
    Write,
}

#[derive(Debug)]
struct Parameter {
    name: String,
    ty: Type,
    mutable: bool,
}

/// A function the machine can run.
#[derive(Debug)]
pub(super) struct Function {
    pub(super) name: String,
    /// The struct whose function it is.
    this: Option<String>,
    receiver: Receiver,
    parameters: Vec<Parameter>,
    returned: Option<Type>,
    body: ast::BlockExpr,
}

impl Function {
    /// Reads a plain `fn` whose signature this reader knows in full.
    pub(super) fn read(function: &ast::Fn, this: Option<&str>, scope: &Scope) -> Option<Self> {
        if !attributes_are_inert(function)
            || function.async_token().is_some()
            || function.unsafe_token().is_some()
            || function.generic_param_list().is_some()
            || function.where_clause().is_some()
        {
            return None;
        }
        let list = function.param_list()?;
        let receiver = match list.self_param() {
            None => Receiver::None,
            Some(own) if own.ty().is_some() || this.is_none() => return None,
            Some(own) => match (own.amp_token().is_some(), own.mut_token().is_some()) {
                (true, true) => Receiver::Write,
                (_, false) => Receiver::Read,
                (false, true) => return None,
            },
        };
        let parameters = list
            .params()
            .map(|parameter| {
                let ast::Pat::IdentPat(pattern) = parameter.pat()? else {
                    return None;
                };
                Some(Parameter {
                    name: bound_name(&pattern)?,
                    ty: scope.ty(&parameter.ty()?, this)?,
                    mutable: pattern.mut_token().is_some(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            name: function.name()?.text().to_string(),
            this: this.map(str::to_string),
            receiver,
            parameters,
            returned: match function.ret_type() {
                Some(returned) => Some(scope.ty(&returned.ty()?, this)?),
                None => None,
            },
            body: function.body()?,
        })
    }

    pub(super) fn same_signature(&self, other: &Self) -> bool {
        self.name == other.name
            && self.receiver == other.receiver
            && self.returned == other.returned
            && self.parameters.len() == other.parameters.len()
            && self
                .parameters
                .iter()
                .zip(&other.parameters)
                .all(|(left, right)| left.name == right.name && left.ty == right.ty)
    }

    pub(super) fn returns(&self) -> bool {
        self.returned.is_some()
    }

    /// The returned value, and the receiver as the call leaves it.
    fn run(
        &self,
        world: &World<'_>,
        code: Code,
        receiver: Option<Value>,
        arguments: Vec<Value>,
        depth: usize,
    ) -> Option<(Option<Value>, Option<Value>)> {
        if arguments.len() != self.parameters.len()
            || receiver.is_some() != (self.receiver != Receiver::None)
        {
            return None;
        }
        let mut machine = Machine::new(world, code, self.this.clone());
        if let Some(receiver) = receiver {
            let mutable = self.receiver == Receiver::Write;
            machine.bind("self".to_string(), receiver, mutable);
        }
        for (parameter, value) in self.parameters.iter().zip(arguments) {
            let value = parameter.ty.hold(value)?;
            machine.bind(parameter.name.clone(), value, parameter.mutable);
        }
        let result = match machine.block(&self.body, self.returned.as_ref(), depth + 1)? {
            Flow::Value(value) => value,
            Flow::Returned(value) => value,
            _ => return None,
        };
        let result = match (&self.returned, result) {
            (Some(ty), Some(value)) => Some(ty.hold(value)?),
            (None, None) => None,
            _ => return None,
        };
        let after = match self.receiver {
            Receiver::Write => Some(machine.slots.into_iter().next()?.value),
            _ => None,
        };
        Some((result, after))
    }
}

/// The names a run used, whose meaning the caller of [`run_test`] checks.
#[derive(Debug, Default)]
pub(super) struct Used {
    /// The paths the test called a free owner by.
    pub(super) callees: BTreeSet<String>,
    /// The structs of the owner's file.
    pub(super) records: BTreeSet<String>,
    /// The functions called on a value of such a struct.
    pub(super) record_methods: BTreeSet<String>,
    /// The methods of the standard library's types.
    pub(super) methods: BTreeSet<String>,
    /// Whether an item of the owner's file beside the owner was used.
    pub(super) items: bool,
    /// Whether the test used a function or a constant beside it.
    pub(super) test_items: bool,
    /// What the test ran the owner on: the receiver, then the arguments.
    pub(super) owner_calls: Vec<Vec<Value>>,
}

/// One version of the program.
struct World<'a> {
    owner: &'a Function,
    scope: &'a Scope,
    /// The items beside the test.
    beside: &'a Scope,
    steps: Cell<usize>,
    /// The assertion that ended the test.
    failed: RefCell<Option<Failed>>,
    used: RefCell<Used>,
}

impl<'a> World<'a> {
    fn new(owner: &'a Function, scope: &'a Scope, beside: &'a Scope) -> Self {
        Self {
            owner,
            scope,
            beside,
            steps: Cell::new(0),
            failed: RefCell::default(),
            used: RefCell::default(),
        }
    }

    /// Runs `name`, of the struct `this` or of the owner's file.
    fn call(
        &self,
        this: Option<&str>,
        name: &str,
        receiver: Option<Value>,
        arguments: Vec<Value>,
        depth: usize,
    ) -> Option<(Option<Value>, Option<Value>)> {
        if self.owner.name == name && self.owner.this.as_deref() == this {
            self.used
                .borrow_mut()
                .owner_calls
                .push(receiver.iter().chain(&arguments).cloned().collect());
            return self
                .owner
                .run(self, Code::Product, receiver, arguments, depth);
        }
        self.used.borrow_mut().items = true;
        match this {
            Some(this) => self.scope.function(this, name),
            None => self.scope.free_function(name, self.scope),
        }?
        .run(self, Code::Product, receiver, arguments, depth)
    }
}

/// An assertion that did not hold.
#[derive(Clone, Debug)]
pub(super) struct Failed {
    pub(super) text: String,
    /// Where it starts in the test's own text; nothing when it is in a
    /// function the test calls.
    pub(super) at: Option<usize>,
    /// Whether it asks for one value. `x >= 12` holds for many.
    pub(super) exact: bool,
}

/// Whose code runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Code {
    /// The project's.
    Product,
    /// The body of the test.
    Test,
    /// A function beside the test.
    Helper,
}

/// How a test ends when its calls run one version of the owner.
pub(super) struct Outcome {
    /// The assertion that failed; nothing when the test passes.
    pub(super) failed: Option<Failed>,
    pub(super) used: Used,
}

/// Runs the test whose body is `body` against `owner`. `scope` holds the items
/// of the owner's file and `beside` those next to the test.
pub(super) fn run_test(
    body: &ast::BlockExpr,
    owner: &Function,
    scope: &Scope,
    beside: &Scope,
) -> Option<Outcome> {
    let world = World::new(owner, scope, beside);
    let ended = Machine::new(&world, Code::Test, None).block(body, None, 0);
    let failed = world.failed.into_inner();
    if failed.is_none() && !matches!(ended, Some(Flow::Value(None))) {
        return None;
    }
    let used = world.used.into_inner();
    (!used.owner_calls.is_empty()).then_some(Outcome { failed, used })
}

/// Whether some input near `calls`, which a test ran the function on, gives
/// two results on its two versions.
pub(super) fn versions_differ(
    new: &Function,
    old: &Function,
    scope: &Scope,
    calls: &[Vec<Value>],
) -> bool {
    let literals: Vec<Value> = [new, old]
        .into_iter()
        .flat_map(|version| version.body.syntax().descendants())
        .filter_map(ast::Literal::cast)
        .filter_map(|written| literal(&ast::Expr::Literal(written)))
        .collect();
    let beside = Scope::default();
    let result = |version: &Function, input: &[Value]| {
        let world = World::new(version, scope, &beside);
        let mut arguments = input.to_vec();
        let receiver = (version.receiver != Receiver::None && !arguments.is_empty())
            .then(|| arguments.remove(0));
        version
            .run(&world, Code::Product, receiver, arguments, 0)
            .map(|result| format!("{result:?}"))
    };
    calls
        .iter()
        .flat_map(|call| one_changed(call, &literals))
        .take(MAX_INPUTS)
        .any(|input| {
            result(new, &input)
                .zip(result(old, &input))
                .is_some_and(|(new, old)| new != old)
        })
}

/// Whether the assertion holds for one value of what it checks: an equality,
/// or a condition that is no comparison (`assert!(f(1))`).
fn asks_for_one_value(assertion: &ast::MacroCall) -> bool {
    fn exact(condition: &ast::Expr, negated: bool) -> bool {
        match condition {
            ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| exact(&inner, negated)),
            ast::Expr::PrefixExpr(not) if not.op_kind() == Some(UnaryOp::Not) => {
                not.expr().is_some_and(|inner| exact(&inner, !negated))
            }
            ast::Expr::BinExpr(both) => match both.op_kind() {
                Some(BinaryOp::LogicOp(LogicOp::And)) => {
                    !negated
                        && [both.lhs(), both.rhs()]
                            .iter()
                            .all(|side| side.as_ref().is_some_and(|side| exact(side, false)))
                }
                Some(BinaryOp::CmpOp(CmpOp::Eq { negated: unequal })) => negated == unequal,
                _ => false,
            },
            _ => true,
        }
    }
    let name = assertion
        .path()
        .map(|path| path.syntax().text().to_string());
    match name.as_deref() {
        Some("assert_eq") => true,
        Some("assert") => macro_arguments(assertion)
            .and_then(|arguments| arguments.into_iter().next())
            .is_some_and(|condition| exact(&condition, false)),
        _ => false,
    }
}

/// The name an identifier pattern binds, by value and perhaps `mut`.
fn bound_name(pattern: &ast::IdentPat) -> Option<String> {
    let name = pattern.name()?.text().to_string();
    (pattern.ref_token().is_none()
        && pattern.at_token().is_none()
        && name.starts_with(|c: char| c == '_' || c.is_ascii_lowercase()))
    .then_some(name)
}

/// A step from a value to a part of it.
enum Part {
    Field(String),
    At(usize),
}

/// The name an identifier pattern binds by value. An upper-case name may be a
/// constant, which binds nothing.
fn plain_binding(pattern: &ast::IdentPat) -> Option<String> {
    pattern
        .mut_token()
        .is_none()
        .then(|| bound_name(pattern))
        .flatten()
}

/// How a block or an expression ends.
enum Flow {
    /// It gives a value, or `()`.
    Value(Option<Value>),
    Returned(Option<Value>),
    Break,
    Continue,
}

struct Slot {
    name: String,
    value: Value,
    mutable: bool,
}

/// One running function, or the running test.
struct Machine<'a> {
    world: &'a World<'a>,
    code: Code,
    /// The struct whose function runs.
    this: Option<String>,
    slots: Vec<Slot>,
    /// Slots below this belong to the code around a running closure.
    closure_base: usize,
}

impl<'a> Machine<'a> {
    fn new(world: &'a World<'a>, code: Code, this: Option<String>) -> Self {
        Self {
            world,
            code,
            this,
            slots: Vec::new(),
            closure_base: 0,
        }
    }

    fn bind(&mut self, name: String, value: Value, mutable: bool) {
        self.slots.push(Slot {
            name,
            value,
            mutable,
        });
    }

    /// The value `expression` names for writing: a local, or a part of one.
    fn place(&mut self, expression: &ast::Expr, depth: usize) -> Option<&mut Value> {
        let mut parts = Vec::new();
        let mut at = expression.clone();
        let name = loop {
            at = match at {
                ast::Expr::PathExpr(path) => break path.syntax().text().to_string(),
                ast::Expr::ParenExpr(inner) => inner.expr()?,
                ast::Expr::FieldExpr(field) => {
                    parts.push(Part::Field(field.name_ref()?.text().to_string()));
                    field.expr()?
                }
                ast::Expr::IndexExpr(index) => {
                    let Value::Int(position, _) = self.value(&index.index()?, None, depth + 1)?
                    else {
                        return None;
                    };
                    parts.push(Part::At(usize::try_from(position).ok()?));
                    index.base()?
                }
                _ => return None,
            };
        };
        let at = self.slots.iter().rposition(|slot| slot.name == name)?;
        // A closure that writes outside itself is not read.
        let base = self.closure_base;
        let slot = self.slots.get_mut(at)?;
        if !slot.mutable || at < base {
            return None;
        }
        let mut value = &mut slot.value;
        for part in parts.into_iter().rev() {
            value = match (value, part) {
                (Value::Record(record), Part::Field(name)) => record
                    .fields
                    .iter_mut()
                    .find(|(field, _)| *field == name)
                    .map(|(_, value)| value)?,
                (Value::Tuple(items), Part::Field(name)) => {
                    items.get_mut(name.parse::<usize>().ok()?)?
                }
                (Value::List(items), Part::At(at)) => items.get_mut(at)?,
                _ => return None,
            };
        }
        Some(value)
    }

    fn step(&mut self, depth: usize) -> Option<()> {
        let steps = self.world.steps.get() + 1;
        self.world.steps.set(steps);
        // Nothing runs after a failed assertion.
        (steps <= MAX_STEPS && depth <= MAX_DEPTH && self.world.failed.borrow().is_none())
            .then_some(())
    }

    fn block(
        &mut self,
        block: &ast::BlockExpr,
        expected: Option<&Type>,
        depth: usize,
    ) -> Option<Flow> {
        self.step(depth)?;
        if block.modifier().is_some() || block.attrs().next().is_some() {
            return None;
        }
        let held = self.slots.len();
        let flow = self.statements(&block.stmt_list()?, expected, depth + 1);
        self.slots.truncate(held);
        flow
    }

    fn statements(
        &mut self,
        list: &ast::StmtList,
        expected: Option<&Type>,
        depth: usize,
    ) -> Option<Flow> {
        for statement in list.statements() {
            match statement {
                ast::Stmt::LetStmt(binding) => {
                    if binding.attrs().next().is_some() || binding.let_else().is_some() {
                        return None;
                    }
                    let ty = match binding.ty() {
                        Some(ty) => Some(self.ty(&ty)?),
                        None => None,
                    };
                    let value = self.value(&binding.initializer()?, ty.as_ref(), depth + 1)?;
                    let value = match ty {
                        Some(ty) => ty.hold(value)?,
                        None => value,
                    };
                    match binding.pat()? {
                        ast::Pat::IdentPat(pattern) if pattern.mut_token().is_some() => {
                            self.bind(bound_name(&pattern)?, value, true);
                        }
                        pattern => {
                            if !self.matches(&pattern, &value, depth + 1)? {
                                return None;
                            }
                        }
                    }
                }
                ast::Stmt::ExprStmt(statement) => {
                    match self.flow(&statement.expr()?, None, depth + 1)? {
                        // A dropped value: nothing in this language acts on
                        // being dropped.
                        Flow::Value(_) => {}
                        other => return Some(other),
                    }
                }
                ast::Stmt::Item(_) => return None,
            }
        }
        match list.tail_expr() {
            Some(tail) => self.flow(&tail, expected, depth + 1),
            None => Some(Flow::Value(None)),
        }
    }

    /// Runs an expression that may leave its block or give no value.
    fn flow(
        &mut self,
        expression: &ast::Expr,
        expected: Option<&Type>,
        depth: usize,
    ) -> Option<Flow> {
        self.step(depth)?;
        match expression {
            ast::Expr::ReturnExpr(returned) => {
                // Inside a closure this would leave the closure only, and a
                // test returns nothing.
                if self.closure_base > 0 || self.code == Code::Test {
                    return None;
                }
                let value = match returned.expr() {
                    Some(value) => Some(self.value(&value, expected, depth + 1)?),
                    None => None,
                };
                Some(Flow::Returned(value))
            }
            ast::Expr::BreakExpr(leave) => {
                (leave.expr().is_none() && leave.lifetime().is_none()).then_some(Flow::Break)
            }
            ast::Expr::ContinueExpr(leave) => leave.lifetime().is_none().then_some(Flow::Continue),
            ast::Expr::BlockExpr(block) => self.block(block, expected, depth + 1),
            ast::Expr::IfExpr(branch) => {
                let held = self.slots.len();
                let taken = self.condition(&branch.condition()?, depth + 1)?;
                let flow = if taken {
                    self.block(&branch.then_branch()?, expected, depth + 1)
                } else {
                    self.slots.truncate(held);
                    match branch.else_branch() {
                        None => Some(Flow::Value(None)),
                        Some(ast::ElseBranch::Block(block)) => {
                            self.block(&block, expected, depth + 1)
                        }
                        Some(ast::ElseBranch::IfExpr(nested)) => {
                            self.flow(&ast::Expr::IfExpr(nested), expected, depth + 1)
                        }
                    }
                };
                self.slots.truncate(held);
                flow
            }
            ast::Expr::MatchExpr(matched) => {
                let value = self.value(&matched.expr()?, None, depth + 1)?;
                for arm in matched.match_arm_list()?.arms() {
                    if arm.attrs().next().is_some() {
                        return None;
                    }
                    let held = self.slots.len();
                    let mut taken = self.matches(&arm.pat()?, &value, depth + 1)?;
                    if taken && let Some(guard) = arm.guard() {
                        taken = self.condition(&guard.condition()?, depth + 1)?;
                    }
                    if taken {
                        let flow = self.flow(&arm.expr()?, expected, depth + 1);
                        self.slots.truncate(held);
                        return flow;
                    }
                    self.slots.truncate(held);
                }
                None
            }
            ast::Expr::ForExpr(repeated) => {
                if repeated.label().is_some() {
                    return None;
                }
                let items = match self.value(&repeated.iterable()?, None, depth + 1)? {
                    Value::List(items) | Value::Items(items) => items,
                    _ => return None,
                };
                let pattern = repeated.pat()?;
                let body = repeated.loop_body()?;
                for item in items {
                    let held = self.slots.len();
                    if !self.matches(&pattern, &item, depth + 1)? {
                        return None;
                    }
                    let flow = self.block(&body, None, depth + 1)?;
                    self.slots.truncate(held);
                    match flow {
                        Flow::Value(_) | Flow::Continue => {}
                        Flow::Break => break,
                        other => return Some(other),
                    }
                }
                Some(Flow::Value(None))
            }
            ast::Expr::WhileExpr(repeated) => {
                if repeated.label().is_some() {
                    return None;
                }
                loop {
                    let held = self.slots.len();
                    if !self.condition(&repeated.condition()?, depth + 1)? {
                        self.slots.truncate(held);
                        return Some(Flow::Value(None));
                    }
                    let flow = self.block(&repeated.loop_body()?, None, depth + 1)?;
                    self.slots.truncate(held);
                    match flow {
                        Flow::Value(_) | Flow::Continue => {}
                        Flow::Break => return Some(Flow::Value(None)),
                        other => return Some(other),
                    }
                }
            }
            ast::Expr::BinExpr(binary)
                if matches!(binary.op_kind(), Some(BinaryOp::Assignment { .. })) =>
            {
                self.assign(binary, depth)?;
                Some(Flow::Value(None))
            }
            ast::Expr::MethodCallExpr(call) if self.writes(call, depth)? => Some(Flow::Value(None)),
            ast::Expr::MethodCallExpr(call) => self.method(call, expected, depth).map(Flow::Value),
            ast::Expr::CallExpr(call) => self.call(call, depth).map(Flow::Value),
            ast::Expr::MacroExpr(invocation) => {
                let call = invocation.macro_call()?;
                match call.path()?.syntax().text().to_string().as_str() {
                    "assert" | "assert_eq" | "assert_ne" => {
                        if self.holds(&call, depth)? {
                            return Some(Flow::Value(None));
                        }
                        let at = call.syntax().text_range().start().into();
                        *self.world.failed.borrow_mut() = Some(Failed {
                            text: call.syntax().text().to_string(),
                            at: (self.code == Code::Test).then_some(at),
                            exact: asks_for_one_value(&call),
                        });
                        None
                    }
                    _ => self
                        .value(expression, expected, depth + 1)
                        .map(|value| Flow::Value(Some(value))),
                }
            }
            other => self
                .value(other, expected, depth + 1)
                .map(|value| Flow::Value(Some(value))),
        }
    }

    /// Whether the assertion macro `call` holds. Only a test's own block may
    /// hold one: `condition`, `value` and a closure never come here.
    fn holds(&mut self, call: &ast::MacroCall, depth: usize) -> Option<bool> {
        if self.code == Code::Product || self.closure_base > 0 {
            return None;
        }
        let arguments = macro_arguments(call)?;
        match (
            call.path()?.syntax().text().to_string().as_str(),
            arguments.as_slice(),
        ) {
            ("assert", [condition, ..]) => match self.value(condition, None, depth + 1)? {
                Value::Bool(holds) => Some(holds),
                _ => None,
            },
            (name, [left, right, ..]) => {
                let left = self.value(left, None, depth + 1)?;
                let right = self.value(right, None, depth + 1)?;
                left.equals(&right)
                    .map(|equal| equal == (name == "assert_eq"))
            }
            _ => None,
        }
    }

    /// A condition, whose `let` patterns bind names for the branch.
    fn condition(&mut self, condition: &ast::Expr, depth: usize) -> Option<bool> {
        self.step(depth)?;
        match condition {
            ast::Expr::LetExpr(binding) => {
                let value = self.value(&binding.expr()?, None, depth + 1)?;
                self.matches(&binding.pat()?, &value, depth + 1)
            }
            ast::Expr::BinExpr(both)
                if matches!(both.op_kind(), Some(BinaryOp::LogicOp(LogicOp::And)))
                    && both
                        .syntax()
                        .descendants()
                        .any(|node| ast::LetExpr::can_cast(node.kind())) =>
            {
                Some(
                    self.condition(&both.lhs()?, depth + 1)?
                        && self.condition(&both.rhs()?, depth + 1)?,
                )
            }
            other => match self.value(other, None, depth + 1)? {
                Value::Bool(value) => Some(value),
                _ => None,
            },
        }
    }

    /// Whether `pattern` matches `value`; its names are bound when it does.
    fn matches(&mut self, pattern: &ast::Pat, value: &Value, depth: usize) -> Option<bool> {
        self.step(depth)?;
        match pattern {
            ast::Pat::WildcardPat(_) => Some(true),
            ast::Pat::ParenPat(inner) => self.matches(&inner.pat()?, value, depth + 1),
            ast::Pat::RefPat(inner) => self.matches(&inner.pat()?, value, depth + 1),
            ast::Pat::IdentPat(name) if name.syntax().text() == "None" => match value {
                Value::None => Some(true),
                Value::Some(_) => Some(false),
                _ => None,
            },
            ast::Pat::IdentPat(name) => {
                self.bind(plain_binding(name)?, value.clone(), false);
                Some(true)
            }
            ast::Pat::LiteralPat(expected) => {
                let mut expected_value = literal(&ast::Expr::Literal(expected.literal()?))?;
                if expected.minus_token().is_some() {
                    let Value::Int(number, _) = expected_value else {
                        return None;
                    };
                    expected_value = Value::untyped(-number);
                }
                expected_value.equals(value)
            }
            ast::Pat::RangePat(range) => {
                let bound = |pattern: Option<ast::Pat>| match pattern {
                    None => Some(None),
                    Some(ast::Pat::LiteralPat(bound)) if bound.minus_token().is_none() => {
                        literal(&ast::Expr::Literal(bound.literal()?)).map(Some)
                    }
                    Some(_) => None,
                };
                let above = match bound(range.start())? {
                    Some(start) => start.order(value)? != Ordering::Greater,
                    None => true,
                };
                let below = match bound(range.end())? {
                    Some(end) => match (value.order(&end)?, range.op_kind()?) {
                        (Ordering::Less, _) | (Ordering::Equal, RangeOp::Inclusive) => true,
                        _ => false,
                    },
                    None => true,
                };
                Some(above && below)
            }
            ast::Pat::OrPat(either) => {
                for pattern in either.pats() {
                    if self.matches(&pattern, value, depth + 1)? {
                        return Some(true);
                    }
                }
                Some(false)
            }
            ast::Pat::TuplePat(tuple) => {
                let Value::Tuple(items) = value else {
                    return None;
                };
                let patterns: Vec<ast::Pat> = tuple.fields().collect();
                if patterns.len() != items.len() {
                    return None;
                }
                for (pattern, item) in patterns.iter().zip(items) {
                    if !self.matches(pattern, item, depth + 1)? {
                        return Some(false);
                    }
                }
                Some(true)
            }
            ast::Pat::TupleStructPat(variant) => {
                let mut fields = variant.fields();
                let (Some(field), None) = (fields.next(), fields.next()) else {
                    return None;
                };
                let held = match (variant.path()?.syntax().text().to_string().as_str(), value) {
                    ("Some", Value::Some(held))
                    | ("Ok", Value::Ok(held))
                    | ("Err", Value::Err(held)) => held,
                    ("Some", Value::None) | ("Ok", Value::Err(_)) | ("Err", Value::Ok(_)) => {
                        return Some(false);
                    }
                    _ => return None,
                };
                self.matches(&field, held, depth + 1)
            }
            _ => None,
        }
    }

    /// `name = value`, `name += value` and the like.
    fn assign(&mut self, binary: &ast::BinExpr, depth: usize) -> Option<()> {
        let value = self.value(&binary.rhs()?, None, depth + 1)?;
        let Some(BinaryOp::Assignment { op }) = binary.op_kind() else {
            return None;
        };
        let place = self.place(&binary.lhs()?, depth)?;
        *place = match (op, &*place, value) {
            (None, held, value) => {
                held.equals(&value)?;
                match (held, value) {
                    (Value::Int(_, Some(range)), Value::Int(number, stated)) => {
                        integer(number, stated.or(Some(*range)))?
                    }
                    (_, value) => value,
                }
            }
            (Some(ArithOp::Add), Value::Text(held), Value::Text(more)) => {
                Value::Text(short(format!("{held}{more}"))?)
            }
            (Some(op), held, value) => arithmetic(op, held, &value)?,
        };
        Some(())
    }

    /// Runs a statement that changes a list, a text or a map in place, and
    /// says whether `call` is one.
    fn writes(&mut self, call: &ast::MethodCallExpr, depth: usize) -> Option<bool> {
        let name = call.name_ref()?.text().to_string();
        if !matches!(
            name.as_str(),
            "push"
                | "push_str"
                | "insert"
                | "clear"
                | "sort"
                | "sort_unstable"
                | "sort_by"
                | "sort_by_key"
                | "reverse"
                | "dedup"
                | "truncate"
        ) {
            return Some(false);
        }
        // A function of a struct may have one of these names.
        let target = call.receiver()?;
        if let Some(Value::Record(_)) = self.value(&target, None, depth + 1) {
            return Some(false);
        }
        self.world.used.borrow_mut().methods.insert(name.clone());
        let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
        if let ("sort_by" | "sort_by_key", [closure]) = (name.as_str(), arguments.as_slice()) {
            let Value::List(items) = self.place(&target, depth)?.clone() else {
                return None;
            };
            let sorted = self.sorted_by(items, closure, name == "sort_by_key", depth)?;
            *self.place(&target, depth)? = Value::List(sorted);
            return Some(true);
        }
        let arguments = arguments
            .iter()
            .map(|argument| self.value(argument, None, depth + 1))
            .collect::<Option<Vec<_>>>()?;
        let place = self.place(&target, depth)?;
        match (name.as_str(), place, arguments.as_slice()) {
            ("push", Value::List(items), [item]) if items.len() < MAX_LENGTH => {
                items.push(item.clone());
            }
            ("push", Value::Text(text), [Value::Char(more)]) if text.len() < MAX_LENGTH => {
                text.push(*more);
            }
            ("push_str", Value::Text(text), [Value::Text(more)])
                if text.len() + more.len() <= MAX_LENGTH =>
            {
                text.push_str(more);
            }
            ("insert", Value::Map(entries), [key, value]) if entries.len() < MAX_LENGTH => {
                enter(entries, key.clone(), value.clone())?;
            }
            ("clear", Value::List(items), []) => items.clear(),
            ("clear", Value::Text(text), []) => text.clear(),
            ("reverse", Value::List(items), []) => items.reverse(),
            ("sort" | "sort_unstable", Value::List(items), []) => *items = sorted(items)?,
            ("truncate", Value::List(items), [Value::Int(length, _)]) => {
                items.truncate(usize::try_from(*length).ok()?);
            }
            ("dedup", Value::List(items), []) => {
                let mut kept: Vec<Value> = Vec::new();
                for item in items.iter() {
                    match kept.last() {
                        Some(last) if last.equals(item)? => {}
                        _ => kept.push(item.clone()),
                    }
                }
                *items = kept;
            }
            _ => return None,
        }
        Some(true)
    }

    /// `items` in the stable order `closure` gives, by comparing two of them or
    /// by the key of one.
    fn sorted_by(
        &mut self,
        items: Vec<Value>,
        closure: &ast::Expr,
        by_key: bool,
        depth: usize,
    ) -> Option<Vec<Value>> {
        let mut sorted: Vec<Value> = Vec::new();
        for item in items {
            let mut at = sorted.len();
            while let Some(before) = at.checked_sub(1).and_then(|at| sorted.get(at)).cloned() {
                let order = if by_key {
                    let left = self.closure(closure, &[before], depth + 1)?;
                    let right = self.closure(closure, std::slice::from_ref(&item), depth + 1)?;
                    left.order(&right)?
                } else {
                    match self.closure(closure, &[before, item.clone()], depth + 1)? {
                        Value::Order(order) => order,
                        _ => return None,
                    }
                };
                if order != Ordering::Greater {
                    break;
                }
                at -= 1;
            }
            sorted.insert(at, item);
        }
        Some(sorted)
    }

    fn value(
        &mut self,
        expression: &ast::Expr,
        expected: Option<&Type>,
        depth: usize,
    ) -> Option<Value> {
        self.step(depth)?;
        match expression {
            ast::Expr::Literal(_) => literal(expression),
            ast::Expr::PathExpr(path) => {
                let name = path.syntax().text().to_string();
                if name == "None" {
                    return Some(Value::None);
                }
                if let Some(value) = self.local(&name) {
                    return Some(value);
                }
                let scope = if self.code == Code::Product {
                    self.world.used.borrow_mut().items = true;
                    self.world.scope
                } else {
                    self.world.used.borrow_mut().test_items = true;
                    self.world.beside
                };
                let (ty, value) = scope.constant(&name, self.world.scope)?;
                // A constant sees the items beside it and no local.
                let value = Machine::new(self.world, self.code, None).value(
                    &value,
                    Some(&ty),
                    depth + 1,
                )?;
                ty.hold(value)
            }
            ast::Expr::ParenExpr(inner) => self.value(&inner.expr()?, expected, depth + 1),
            ast::Expr::RefExpr(inner) => {
                if inner.mut_token().is_some() || inner.raw_token().is_some() {
                    return None;
                }
                self.value(&inner.expr()?, expected, depth + 1)
            }
            ast::Expr::PrefixExpr(prefix) => {
                let value = self.value(&prefix.expr()?, None, depth + 1)?;
                match (prefix.op_kind()?, value) {
                    (UnaryOp::Deref, value) => Some(value),
                    (UnaryOp::Not, Value::Bool(value)) => Some(Value::Bool(!value)),
                    // A literal fits its type on both sides of zero.
                    (UnaryOp::Neg, Value::Int(number @ 0.., None)) => Some(Value::untyped(-number)),
                    (UnaryOp::Neg, Value::Int(number, ty)) => integer(-number, ty),
                    _ => None,
                }
            }
            ast::Expr::BinExpr(binary) => self.binary(binary, depth),
            ast::Expr::TupleExpr(tuple) => tuple
                .fields()
                .map(|field| self.value(&field, None, depth + 1))
                .collect::<Option<Vec<_>>>()
                .filter(|fields| !fields.is_empty())
                .map(Value::Tuple),
            ast::Expr::ArrayExpr(array) => match array.kind() {
                ast::ArrayExprKind::ElementList(items) => items
                    .map(|item| self.value(&item, None, depth + 1))
                    .collect::<Option<Vec<_>>>()
                    .map(Value::List),
                ast::ArrayExprKind::Repeat {
                    initializer,
                    repeat,
                } => {
                    let item = self.value(&initializer?, None, depth + 1)?;
                    let Value::Int(count, _) = self.value(&repeat?, None, depth + 1)? else {
                        return None;
                    };
                    let count = usize::try_from(count).ok()?;
                    (count <= MAX_LENGTH).then(|| Value::List(vec![item; count]))
                }
            },
            ast::Expr::IndexExpr(index) => {
                let base = self.value(&index.base()?, None, depth + 1)?;
                let at = self.value(&index.index()?, None, depth + 1)?;
                match (base, at) {
                    (Value::List(items), Value::Int(at, _)) => {
                        items.get(usize::try_from(at).ok()?).cloned()
                    }
                    (Value::Map(entries), key) => looked_up(&entries, &key)?,
                    _ => None,
                }
            }
            ast::Expr::FieldExpr(field) => {
                let name = field.name_ref()?.text().to_string();
                match self.value(&field.expr()?, None, depth + 1)? {
                    Value::Tuple(items) => items.get(name.parse::<usize>().ok()?).cloned(),
                    Value::Record(record) => record
                        .fields
                        .into_iter()
                        .find(|(field, _)| *field == name)
                        .map(|(_, value)| value),
                    _ => None,
                }
            }
            ast::Expr::RangeExpr(range) => {
                let start = self.value(&range.start()?, None, depth + 1)?;
                let end = self.value(&range.end()?, None, depth + 1)?;
                let (Value::Int(start, first), Value::Int(end, second)) = (start, end) else {
                    return None;
                };
                let end = match range.op_kind()? {
                    RangeOp::Exclusive => end,
                    RangeOp::Inclusive => end + 1,
                };
                let ty = first.or(second);
                if end - start > MAX_LENGTH as i128 {
                    return None;
                }
                Some(Value::Items(
                    (start..end).map(|at| Value::Int(at, ty)).collect(),
                ))
            }
            ast::Expr::CastExpr(cast) => {
                let Value::Int(number, _) = self.value(&cast.expr()?, None, depth + 1)? else {
                    return None;
                };
                // A number the new type does not hold would wrap.
                match self.ty(&cast.ty()?)? {
                    Type::Int(range) => integer(number, Some(range)),
                    _ => None,
                }
            }
            ast::Expr::TryExpr(tried) => match self.value(&tried.expr()?, None, depth + 1)? {
                // The early exit is left unread.
                Value::Some(value) | Value::Ok(value) => Some(*value),
                _ => None,
            },
            ast::Expr::IfExpr(_) | ast::Expr::MatchExpr(_) | ast::Expr::BlockExpr(_) => {
                match self.flow(expression, expected, depth + 1)? {
                    Flow::Value(value) => value,
                    // `return` or `break` inside an operand.
                    _ => None,
                }
            }
            ast::Expr::CallExpr(call) => self.call(call, depth)?,
            ast::Expr::MethodCallExpr(call) => self.method(call, expected, depth)?,
            ast::Expr::RecordExpr(record) => self.record(record, depth),
            ast::Expr::MacroExpr(invocation) => {
                let call = invocation.macro_call()?;
                match call.path()?.syntax().text().to_string().as_str() {
                    "vec" => {
                        let tokens = call.token_tree()?.syntax().text().to_string();
                        let inner = tokens.trim();
                        let inner = inner.get(1..inner.len().checked_sub(1)?)?;
                        let array = parse_expression(&format!("[{inner}]"))?;
                        matches!(array, ast::Expr::ArrayExpr(_))
                            .then(|| self.value(&array, None, depth + 1))?
                    }
                    "format" => self.formatted(&call, depth),
                    "matches" => {
                        let tokens = call.token_tree()?.syntax().text().to_string();
                        let inner = tokens.trim();
                        let inner = inner.get(1..inner.len().checked_sub(1)?)?;
                        let (value, pattern) = inner.split_once(',')?;
                        let whole = format!(
                            "match {value} {{ {} => true, _ => false }}",
                            pattern.trim().trim_end_matches(',')
                        );
                        let whole = parse_expression(&whole)?;
                        matches!(&whole, ast::Expr::MatchExpr(matched)
                            if matched.match_arm_list()?.arms().count() == 2)
                        .then(|| self.value(&whole, None, depth + 1))?
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn binary(&mut self, binary: &ast::BinExpr, depth: usize) -> Option<Value> {
        let left = self.value(&binary.lhs()?, None, depth + 1)?;
        match (binary.op_kind()?, left) {
            (BinaryOp::LogicOp(op), Value::Bool(left)) => {
                if left == matches!(op, LogicOp::Or) {
                    return Some(Value::Bool(left));
                }
                match self.value(&binary.rhs()?, None, depth + 1)? {
                    right @ Value::Bool(_) => Some(right),
                    _ => None,
                }
            }
            (BinaryOp::CmpOp(CmpOp::Eq { negated }), left) => {
                let right = self.value(&binary.rhs()?, None, depth + 1)?;
                left.equals(&right)
                    .map(|equal| Value::Bool(equal != negated))
            }
            (BinaryOp::CmpOp(CmpOp::Ord { ordering, strict }), left) => {
                let right = self.value(&binary.rhs()?, None, depth + 1)?;
                let order = left.order(&right)?;
                let wanted = match ordering {
                    ast::Ordering::Less => Ordering::Less,
                    ast::Ordering::Greater => Ordering::Greater,
                };
                Some(Value::Bool(
                    order == wanted || (!strict && order == Ordering::Equal),
                ))
            }
            (BinaryOp::ArithOp(op), left) => {
                let right = self.value(&binary.rhs()?, None, depth + 1)?;
                match (op, &left, &right) {
                    (ArithOp::Add, Value::Text(left), Value::Text(right)) => {
                        Some(Value::Text(short(format!("{left}{right}"))?))
                    }
                    _ => arithmetic(op, &left, &right),
                }
            }
            _ => None,
        }
    }

    fn local(&self, name: &str) -> Option<Value> {
        self.slots
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .map(|slot| slot.value.clone())
    }

    fn ty(&self, ty: &ast::Type) -> Option<Type> {
        self.world.scope.ty(ty, self.this.as_deref())
    }

    /// The struct of the owner's file that `name` means here.
    fn struct_named(&self, name: &str) -> Option<String> {
        let name = match (name, &self.this) {
            ("Self", Some(this)) => this.clone(),
            _ => name.to_string(),
        };
        if !self.world.scope.is_record(&name) {
            return None;
        }
        self.world.used.borrow_mut().records.insert(name.clone());
        Some(name)
    }

    /// `Point { x: 1, y }`
    fn record(&mut self, literal: &ast::RecordExpr, depth: usize) -> Option<Value> {
        let name = self.struct_named(&compact(literal.path()?.syntax()))?;
        let declared = self.world.scope.record(&name)?;
        let list = literal.record_expr_field_list()?;
        let mut given = Vec::new();
        for field in list.fields() {
            if field.attrs().next().is_some() {
                return None;
            }
            let at = field.field_name()?.text().to_string();
            let ty = declared.fields.iter().find(|(name, _)| *name == at);
            let value = self.value(&field.expr()?, ty.map(|(_, ty)| ty), depth + 1)?;
            given.push((at, value));
        }
        // `..rest`
        let rest = match (list.dotdot_token(), list.spread()) {
            (None, _) => Vec::new(),
            (Some(_), Some(rest)) => match self.value(&rest, None, depth + 1) {
                Some(Value::Record(rest)) if rest.name == name => rest.fields,
                Some(_) => return None,
                None if compact(rest.syntax()) == "Default::default()" => {
                    match self.default(&name, depth)? {
                        Value::Record(rest) => rest.fields,
                        _ => return None,
                    }
                }
                None => return None,
            },
            (Some(_), None) => return None,
        };
        let mut fields = Vec::new();
        for (at, ty) in &declared.fields {
            let (_, value) = given
                .iter()
                .chain(&rest)
                .find(|(field, _)| field == at)
                .cloned()?;
            fields.push((at.clone(), ty.hold(value)?));
        }
        Some(Value::Record(Record {
            name,
            fields,
            compares: declared.derives("PartialEq"),
            clones: declared.derives("Clone"),
        }))
    }

    /// `Id(7)` or `Self(7)`.
    fn tuple_struct(&self, name: String, arguments: Vec<Value>) -> Option<Value> {
        let declared = self.world.scope.record(&name)?;
        if !declared.is_tuple || declared.fields.len() != arguments.len() {
            return None;
        }
        let fields = declared
            .fields
            .iter()
            .zip(arguments)
            .map(|((at, ty), value)| Some((at.clone(), ty.hold(value)?)))
            .collect::<Option<Vec<_>>>()?;
        Some(Value::Record(Record {
            name,
            fields,
            compares: declared.derives("PartialEq"),
            clones: declared.derives("Clone"),
        }))
    }

    /// `Point::default()`, derived or written in the owner's file.
    fn default(&mut self, name: &str, depth: usize) -> Option<Value> {
        self.step(depth)?;
        let declared = self.world.scope.record(name)?;
        if !declared.derives("Default") {
            return self
                .world
                .call(Some(name), "default", None, Vec::new(), depth + 1)?
                .0;
        }
        let mut fields = Vec::new();
        for (at, ty) in &declared.fields {
            let value = match ty {
                Type::Record(name) => self.default(name, depth + 1)?,
                ty => ty.default()?,
            };
            fields.push((at.clone(), value));
        }
        Some(Value::Record(Record {
            name: name.to_string(),
            fields,
            compares: declared.derives("PartialEq"),
            clones: declared.derives("Clone"),
        }))
    }

    /// What a call gives; nothing inside when it gives `()`.
    fn call(&mut self, call: &ast::CallExpr, depth: usize) -> Option<Option<Value>> {
        let callee = compact(call.expr()?.syntax());
        let arguments = call
            .arg_list()?
            .args()
            .map(|argument| self.value(&argument, None, depth + 1))
            .collect::<Option<Vec<_>>>()?;
        let (path, name) = match callee.rsplit_once("::") {
            Some((path, name)) => (Some(path), name),
            None => (None, callee.as_str()),
        };
        if let Some(this) = self.struct_named(&callee) {
            return self.tuple_struct(this, arguments).map(Some);
        }
        if let Some(this) = path.and_then(|path| self.struct_named(path)) {
            if name == "default" && arguments.is_empty() {
                return self.default(&this, depth + 1).map(Some);
            }
            return self
                .world
                .call(Some(&this), name, None, arguments, depth + 1)
                .map(|(value, _)| value);
        }
        let owner = self.world.owner;
        if self.code != Code::Product && owner.this.is_none() && owner.name == name {
            self.world.used.borrow_mut().callees.insert(callee.clone());
            return self
                .world
                .call(None, name, None, arguments, depth + 1)
                .map(|(value, _)| value);
        }
        if path.is_none()
            && name.starts_with(|c: char| c == '_' || c.is_ascii_lowercase())
            && self.local(name).is_none()
        {
            if self.code == Code::Product {
                return self
                    .world
                    .call(None, name, None, arguments, depth + 1)
                    .map(|(value, _)| value);
            }
            self.world.used.borrow_mut().test_items = true;
            return self
                .world
                .beside
                .free_function(name, self.world.scope)?
                .run(self.world, Code::Helper, None, arguments, depth + 1)
                .map(|(value, _)| value);
        }
        constructed(&callee, arguments).map(Some)
    }

    /// Runs the closure `argument` on `values`.
    fn closure(&mut self, argument: &ast::Expr, values: &[Value], depth: usize) -> Option<Value> {
        let ast::Expr::ClosureExpr(closure) = argument else {
            return None;
        };
        if closure.async_token().is_some() || closure.ret_type().is_some() {
            return None;
        }
        let parameters: Vec<ast::Param> = closure.param_list()?.params().collect();
        if parameters.len() != values.len() {
            return None;
        }
        let (held, base) = (self.slots.len(), self.closure_base);
        self.closure_base = held.max(1);
        let mut run = || {
            for (parameter, value) in parameters.iter().zip(values) {
                if parameter.ty().is_some() || !self.matches(&parameter.pat()?, value, depth + 1)? {
                    return None;
                }
            }
            self.value(&closure.body()?, None, depth + 1)
        };
        let value = run();
        self.slots.truncate(held);
        self.closure_base = base;
        value
    }

    fn holds_for(&mut self, test: &ast::Expr, value: &Value, depth: usize) -> Option<bool> {
        match self.closure(test, std::slice::from_ref(value), depth + 1)? {
            Value::Bool(holds) => Some(holds),
            _ => None,
        }
    }

    fn method(
        &mut self,
        call: &ast::MethodCallExpr,
        expected: Option<&Type>,
        depth: usize,
    ) -> Option<Option<Value>> {
        let name = call.name_ref()?.text().to_string();
        let target = call.receiver()?;
        let receiver = self.value(&target, None, depth + 1)?;
        let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
        if let Value::Record(record) = &receiver
            && !(name == "clone" && record.clones)
        {
            let this = record.name.clone();
            let arguments = arguments
                .iter()
                .map(|argument| self.value(argument, None, depth + 1))
                .collect::<Option<Vec<_>>>()?;
            {
                let mut used = self.world.used.borrow_mut();
                used.records.insert(this.clone());
                used.record_methods.insert(name.clone());
            }
            let (value, after) =
                self.world
                    .call(Some(&this), &name, Some(receiver), arguments, depth + 1)?;
            if let Some(after) = after {
                *self.place(&target, depth)? = after;
            }
            return Some(value);
        }
        self.world.used.borrow_mut().methods.insert(name.clone());
        // `collect::<Vec<_>>()`, `sum::<i64>()`
        let stated = match call.generic_arg_list() {
            None => None,
            Some(list) => {
                let mut stated = list.generic_args();
                let (Some(ast::GenericArg::TypeArg(only)), None) = (stated.next(), stated.next())
                else {
                    return None;
                };
                if !matches!(name.as_str(), "collect" | "sum" | "product") {
                    return None;
                }
                Some(self.ty(&only.ty()?)?)
            }
        };
        if name == "collect" {
            let (Value::Items(items), []) = (receiver, arguments.as_slice()) else {
                return None;
            };
            return collected(items, stated.as_ref().or(expected)?).map(Some);
        }
        if let [first, closure @ ast::Expr::ClosureExpr(_)] = arguments.as_slice()
            && matches!(name.as_str(), "fold" | "map_or")
        {
            let mut value = self.value(first, None, depth + 1)?;
            return match (name.as_str(), receiver) {
                ("fold", Value::Items(items)) => {
                    for item in items {
                        value = self.closure(closure, &[value, item], depth + 1)?;
                    }
                    Some(Some(value))
                }
                ("map_or", Value::Some(held) | Value::Ok(held)) => {
                    self.closure(closure, &[*held], depth + 1).map(Some)
                }
                ("map_or", Value::None | Value::Err(_)) => Some(Some(value)),
                _ => None,
            };
        }
        if let [closure @ ast::Expr::ClosureExpr(_)] = arguments.as_slice() {
            return self.with_closure(&name, receiver, closure, depth).map(Some);
        }
        let arguments = arguments
            .iter()
            .map(|argument| self.value(argument, None, depth + 1))
            .collect::<Option<Vec<_>>>()?;
        plain_method(&name, receiver, &arguments, stated.as_ref()).map(Some)
    }

    fn with_closure(
        &mut self,
        name: &str,
        receiver: Value,
        closure: &ast::Expr,
        depth: usize,
    ) -> Option<Value> {
        match (receiver, name) {
            (Value::Items(items), "filter") => {
                let mut kept = Vec::new();
                for item in items {
                    if self.holds_for(closure, &item, depth)? {
                        kept.push(item);
                    }
                }
                Some(Value::Items(kept))
            }
            (Value::Items(items), "map") => items
                .iter()
                .map(|item| self.closure(closure, std::slice::from_ref(item), depth + 1))
                .collect::<Option<Vec<_>>>()
                .map(Value::Items),
            (Value::Items(items), "filter_map") => {
                let mut kept = Vec::new();
                for item in &items {
                    match self.closure(closure, std::slice::from_ref(item), depth + 1)? {
                        Value::Some(value) => kept.push(*value),
                        Value::None => {}
                        _ => return None,
                    }
                }
                Some(Value::Items(kept))
            }
            (Value::Items(items), "any" | "all" | "find" | "position") => {
                let mut found = None;
                for (at, item) in items.iter().enumerate() {
                    if self.holds_for(closure, item, depth)? != (name == "all") {
                        found = Some((at, item.clone()));
                        break;
                    }
                }
                match name {
                    "any" => Some(Value::Bool(found.is_some())),
                    "all" => Some(Value::Bool(found.is_none())),
                    "find" => Some(Value::option(found.map(|(_, item)| item))),
                    _ => match found {
                        Some((at, _)) => Some(Value::Some(Box::new(Value::size(at)?))),
                        None => Some(Value::None),
                    },
                }
            }
            // Of equal keys `max` keeps the last item and `min` the first.
            (Value::Items(items), "max_by_key" | "min_by_key") => {
                let mut best: Option<(Value, Value)> = None;
                for item in items {
                    let key = self.closure(closure, std::slice::from_ref(&item), depth + 1)?;
                    let better = match &best {
                        None => true,
                        Some((held, _)) => match key.order(held)? {
                            Ordering::Less => name == "min_by_key",
                            Ordering::Equal => name == "max_by_key",
                            Ordering::Greater => name == "max_by_key",
                        },
                    };
                    if better {
                        best = Some((key, item));
                    }
                }
                Some(Value::option(best.map(|(_, item)| item)))
            }
            (Value::Items(items), "skip_while") => {
                let mut kept = Vec::new();
                for item in items {
                    if !kept.is_empty() || !self.holds_for(closure, &item, depth)? {
                        kept.push(item);
                    }
                }
                Some(Value::Items(kept))
            }
            (Value::Items(items), "take_while") => {
                let mut kept = Vec::new();
                for item in items {
                    if !self.holds_for(closure, &item, depth)? {
                        break;
                    }
                    kept.push(item);
                }
                Some(Value::Items(kept))
            }
            (Value::Some(value), "map") => Some(Value::Some(Box::new(self.closure(
                closure,
                &[*value],
                depth + 1,
            )?))),
            (Value::Some(value), "and_then") => self.closure(closure, &[*value], depth + 1),
            (Value::Some(value), "filter") => {
                let kept = self.holds_for(closure, &value, depth)?;
                Some(if kept {
                    Value::Some(value)
                } else {
                    Value::None
                })
            }
            (Value::Some(value), "is_some_and") => {
                self.holds_for(closure, &value, depth).map(Value::Bool)
            }
            (Value::None, "is_some_and") => Some(Value::Bool(false)),
            (Value::None, "map" | "and_then" | "filter") => Some(Value::None),
            (Value::None, "unwrap_or_else") => self.closure(closure, &[], depth + 1),
            (Value::None, "ok_or_else") => Some(Value::Err(Box::new(self.closure(
                closure,
                &[],
                depth + 1,
            )?))),
            (Value::Some(value), "ok_or_else") => Some(Value::Ok(value)),
            (Value::Some(value) | Value::Ok(value), "unwrap_or_else") => Some(*value),
            (Value::Ok(value), "map") => Some(Value::Ok(Box::new(self.closure(
                closure,
                &[*value],
                depth + 1,
            )?))),
            (Value::Ok(value), "and_then") => self.closure(closure, &[*value], depth + 1),
            (error @ Value::Err(_), "map" | "and_then") => Some(error),
            (Value::Err(error), "map_err") => Some(Value::Err(Box::new(self.closure(
                closure,
                &[*error],
                depth + 1,
            )?))),
            (value @ Value::Ok(_), "map_err") => Some(value),
            _ => None,
        }
    }

    /// The text of `format!("..", args)`. A placeholder may be empty, a
    /// position or a name, with a width and a leading `0` for an integer.
    fn formatted(&mut self, call: &ast::MacroCall, depth: usize) -> Option<Value> {
        let arguments = macro_arguments(call)?;
        let (template, arguments) = arguments.split_first()?;
        let Value::Text(template) = literal(template)? else {
            return None;
        };
        let arguments = arguments
            .iter()
            .map(|argument| self.value(argument, None, depth + 1))
            .collect::<Option<Vec<_>>>()?;
        let mut text = String::new();
        let mut next = 0usize;
        let mut rest = template.chars().peekable();
        while let Some(letter) = rest.next() {
            match letter {
                '{' if rest.next_if_eq(&'{').is_some() => text.push('{'),
                '}' => {
                    rest.next_if_eq(&'}')?;
                    text.push('}');
                }
                '{' => {
                    let mut inside = String::new();
                    loop {
                        match rest.next()? {
                            '}' => break,
                            c if c == '_' || c == ':' || c.is_ascii_alphanumeric() => {
                                inside.push(c);
                            }
                            _ => return None,
                        }
                    }
                    let (name, width) = inside.split_once(':').unwrap_or((&inside, ""));
                    let value = if name.is_empty() {
                        next += 1;
                        arguments.get(next - 1).cloned()?
                    } else if let Ok(at) = name.parse::<usize>() {
                        arguments.get(at).cloned()?
                    } else {
                        self.local(name)?
                    };
                    let shown = value.displayed()?;
                    if width.is_empty() {
                        text.push_str(&shown);
                    } else {
                        let zeros = width.starts_with('0');
                        let width: usize = width.parse().ok()?;
                        let Value::Int(0.., _) = value else {
                            return None;
                        };
                        if width > 64 {
                            return None;
                        }
                        let fill = if zeros { '0' } else { ' ' };
                        text.extend(std::iter::repeat_n(fill, width.saturating_sub(shown.len())));
                        text.push_str(&shown);
                    }
                }
                other => text.push(other),
            }
        }
        Some(Value::Text(short(text)?))
    }
}

/// The comma-separated arguments of a macro call.
fn macro_arguments(call: &ast::MacroCall) -> Option<Vec<ast::Expr>> {
    let tokens = call.token_tree()?.syntax().text().to_string();
    let inner = tokens.trim();
    let inner = inner.get(1..inner.len().checked_sub(1)?)?;
    let ast::Expr::CallExpr(parsed) = parse_expression(&format!("ripr_arguments({inner})"))? else {
        return None;
    };
    Some(parsed.arg_list()?.args().collect())
}

/// The standard library's constructors.
fn constructed(callee: &str, arguments: Vec<Value>) -> Option<Value> {
    let mut arguments = arguments.into_iter();
    match (callee, arguments.next(), arguments.next()) {
        ("Some", Some(value), None) => Some(Value::Some(Box::new(value))),
        ("Ok", Some(value), None) => Some(Value::Ok(Box::new(value))),
        ("Err", Some(value), None) => Some(Value::Err(Box::new(value))),
        ("String::new", None, None) => Some(Value::Text(String::new())),
        ("String::from", Some(text @ Value::Text(_)), None) => Some(text),
        ("Vec::new", None, None) => Some(Value::List(Vec::new())),
        ("Vec::from", Some(items @ Value::List(_)), None) => Some(items),
        (
            "HashMap::new"
            | "BTreeMap::new"
            | "std::collections::HashMap::new"
            | "std::collections::BTreeMap::new",
            None,
            None,
        ) => Some(Value::Map(Vec::new())),
        (
            "HashMap::from"
            | "BTreeMap::from"
            | "std::collections::HashMap::from"
            | "std::collections::BTreeMap::from",
            Some(Value::List(entries)),
            None,
        ) => mapped(entries),
        _ => None,
    }
}
