//! Objects that change: `box.add(1); expect(box.items).toEqual([1])` (#21640).
//!
//! What such an object holds depends on every call before the assertion. So
//! the setup and the body of the test run statement by statement, up to the
//! assertion and again for each one. Outside such a run no object of the class
//! is made, and a statement that is not read ends the reading.

use super::super::{facts, values::Instance};
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(in super::super) struct Order<'a> {
    /// The owner is a member of a class whose objects change.
    pub(in super::super) stateful: bool,
    /// A test, or one probe, is running in order.
    pub(super) running: bool,
    /// The setup of the tests around the assertion, each with its frame.
    pub(in super::super) hooks: Vec<(usize, &'a FunctionBody<'a>)>,
    /// The parts of the test file that ran.
    pub(in super::super) ran: BTreeSet<(u32, u32)>,
    /// The object a probe ran on, as the call left it.
    pub(in super::super) left: Option<Value<'a>>,
    /// The objects the owner ran on since the last look.
    receivers: Vec<Value<'a>>,
    /// Classes already looked at, by their address.
    steady: BTreeMap<usize, bool>,
}

impl<'a> Run<'a> {
    pub(super) fn is_steady(&mut self, class: &'a Class<'a>) -> bool {
        *self
            .order
            .steady
            .entry(std::ptr::from_ref(class).addr())
            .or_insert_with(|| classes::is_steady(class))
    }

    /// The class `name` stands for in `frame`, and the frame it was written in.
    pub(super) fn class_named(&self, name: &str, frame: usize) -> Option<(&'a Class<'a>, usize)> {
        let (at, slot) = self.find(name, frame)?;
        match self.frames.get(at)?.names.get(slot)?.1 {
            Binding::Class(class) => Some((class, at)),
            _ => None,
        }
    }

    /// Runs `code` as one call from outside.
    pub(in super::super) fn in_order<T>(
        &mut self,
        code: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        let running = std::mem::replace(&mut self.order.running, true);
        self.outer_calls += 1;
        let outer = self.outer_call.replace(self.outer_calls);
        let value = code(self);
        self.outer_call = outer;
        self.order.running = running;
        value
    }

    /// The names in `frame` that the setup gives a new value for each test.
    pub(in super::super) fn reset(&mut self, frame: usize, names: Vec<&'a str>) -> Option<()> {
        let scope = self.frames.get_mut(frame)?;
        let unread = names.iter().map(|name| (*name, Binding::Unread));
        scope.names.extend(unread);
        scope.resets = names;
        Some(())
    }

    /// Runs the setup, then `body` up to the assertion that observes the
    /// expression at `at`; gives the frame it is read in.
    pub(in super::super) fn test_up_to(
        &mut self,
        body: &'a FunctionBody<'a>,
        at: u32,
        around: usize,
    ) -> Option<usize> {
        let place = body.statements.iter().position(|statement| {
            assertion(statement).is_some_and(|call| observes_at(&call.callee, &call.arguments, at))
        })?;
        for (frame, hook) in self.order.hooks.clone() {
            let inner = self.frame(Some(frame), false, Vec::new());
            match self.block(&hook.statements, inner)? {
                Flow::Next | Flow::Return(_) => {}
                Flow::Break | Flow::Continue => return None,
            }
            self.order.ran.insert((hook.span.start, hook.span.end));
        }
        let names = declared_names(&body.statements)
            .into_iter()
            .map(|(name, binding)| match binding {
                Binding::Function(function) => (name, Binding::Function(function)),
                _ => (name, Binding::Unread),
            })
            .collect();
        let frame = self.frame(Some(around), false, names);
        for statement in body.statements.get(..place)? {
            match assertion(statement) {
                Some(call) => self.check(call, frame)?,
                None => match self.statement(statement, frame)? {
                    Flow::Next => {}
                    _ => return None,
                },
            }
        }
        self.order.ran.insert((body.span.start, at));
        Some(frame)
    }

    /// Reads what an assertion before the one at hand reads: that can change
    /// the object too (`expect(queue.take()).toBe(1)`).
    fn check(&mut self, call: &'a CallExpression<'a>, frame: usize) -> Option<()> {
        let mut calls = vec![call];
        let mut link = &call.callee;
        loop {
            link = match link {
                Expression::CallExpression(inner) => {
                    calls.push(inner);
                    &inner.callee
                }
                other => match other.as_member_expression() {
                    Some(member) => member.object(),
                    None => break,
                },
            };
        }
        let throws = call
            .callee
            .as_member_expression()
            .and_then(MemberExpression::static_property_name)
            .is_some_and(|matcher| matcher.to_ascii_lowercase().contains("throw"));
        let mut observed = Vec::new();
        for call in calls.into_iter().rev() {
            observed.extend(self.arguments(&call.arguments, frame)?);
        }
        if throws {
            let run = observed.first()?;
            if !matches!(run, Value::Func(callback) if callback.params.items.is_empty()) {
                return None;
            }
            self.outcome(run, Vec::new())?;
        }
        Some(())
    }

    /// Keeps the object the owner is about to run on.
    pub(super) fn note_receiver(&mut self, function: &Func<'a>) {
        if self.order.running
            && let Some(object) = self.receiver(function).cloned()
            && !self
                .order
                .receivers
                .iter()
                .any(|known| known.strictly_equals(&object) == Some(true))
        {
            self.order.receivers.push(object);
        }
    }

    /// Whether the test just read left the same objects behind in both runs.
    pub(in super::super) fn left_alike(&mut self, other: &mut Self) -> bool {
        let mine = std::mem::take(&mut self.order.receivers);
        let theirs = std::mem::take(&mut other.order.receivers);
        mine.len() == theirs.len() && mine.iter().zip(&theirs).all(|(a, b)| a.may_be_alike(b))
    }

    /// The object that changes which `name` holds.
    pub(super) fn changing(&self, name: &str, frame: usize) -> Option<Rc<Instance<'a>>> {
        let (at, slot) = self.find(name, frame)?;
        match &self.frames.get(at)?.names.get(slot)?.1 {
            Binding::Value(Value::Instance(holder)) if holder.changes => Some(holder.clone()),
            _ => None,
        }
    }

    /// Whether `name` holds an object of a class: its `push` is the class's.
    pub(super) fn is_an_instance(&self, name: &str, frame: usize) -> bool {
        self.find(name, frame)
            .and_then(|(at, slot)| self.frames.get(at)?.names.get(slot))
            .is_some_and(|(_, held)| matches!(held, Binding::Value(Value::Instance(_))))
    }

    /// Whether `name` is a variable that holds an array now.
    pub(super) fn holds_an_array(&self, name: &str, frame: usize) -> bool {
        self.find(name, frame)
            .and_then(|(at, slot)| self.frames.get(at)?.names.get(slot))
            .is_some_and(|(_, held)| matches!(held, Binding::Value(Value::Arr(_))))
    }

    /// `out.sort()`, `out.pop()` on an array nothing else holds (#23103).
    pub(super) fn rewrite(
        &mut self,
        name: &str,
        method: &str,
        args: Vec<Value<'a>>,
        frame: usize,
    ) -> Option<Value<'a>> {
        for value in &args {
            value.fits(1)?;
        }
        let Value::Arr(items) = self.held(name, frame)? else {
            return None;
        };
        if !matches!(method, "sort" | "reverse" | "fill") {
            return change_items(Rc::get_mut(items)?, method, args);
        }
        // A comparison function runs while the array is read, and may not
        // change it.
        let before = Rc::clone(items);
        let after = match method {
            "sort" => builtins::sorted(self, &before, &args)?,
            "reverse" => {
                budget::spend(1 + before.len() / 16)?;
                Value::array(before.iter().rev().cloned().collect())?
            }
            _ => builtins::array_method(self, &before, method, &args)?,
        };
        drop(before);
        let Value::Arr(after) = after else {
            return None;
        };
        let Value::Arr(items) = self.held(name, frame)? else {
            return None;
        };
        *Rc::get_mut(items)? = after.to_vec();
        Some(Value::Arr(Rc::clone(items)))
    }

    /// `this.items` where `this` changes; the inner `None` for any other
    /// expression.
    pub(super) fn changing_field(
        &mut self,
        expression: &'a Expression<'a>,
        frame: usize,
    ) -> Option<Option<(Rc<Instance<'a>>, String)>> {
        let Some(member) = unwrapped(expression).as_member_expression() else {
            return Some(None);
        };
        // A computed name would be worked out twice.
        if member.optional() || matches!(member, MemberExpression::ComputedMemberExpression(_)) {
            return Some(None);
        }
        let Some(holder) = written_object(member).and_then(|name| self.changing(name, frame))
        else {
            return Some(None);
        };
        let field = self.member_name(member, frame)?;
        Some(Some((holder, field)))
    }

    /// What an assignment to `member` changes a member of.
    pub(super) fn written_place(
        &mut self,
        member: &'a MemberExpression<'a>,
        frame: usize,
    ) -> Option<Place<'a>> {
        if let Some(name) = written_object(member) {
            return Some(Place::Name(name));
        }
        let (holder, field) = self.changing_field(member.object(), frame)??;
        Some(Place::Field(holder, field))
    }

    pub(super) fn held_at(
        &mut self,
        place: &Place<'a>,
        name: &str,
        frame: usize,
    ) -> Option<Value<'a>> {
        let object = match place {
            Place::Name(object) => self.read(object, frame)?,
            Place::Field(holder, field) => holder.own(field)?,
        };
        self.member(&object, name)
    }

    pub(super) fn write_at(
        &mut self,
        place: &Place<'a>,
        name: String,
        value: Value<'a>,
        frame: usize,
    ) -> Option<()> {
        match place {
            Place::Name(object) => self.write_member(object, name, value, frame),
            Place::Field(holder, field) => change_item(holder, field, name, value),
        }
    }
}

/// Where a written member stands.
pub(super) enum Place<'a> {
    /// `out.n = 1`, `this.n = 1`.
    Name(&'a str),
    /// `this.counts[key] = 1`: a field of an object that changes.
    Field(Rc<Instance<'a>>, String),
}

/// The call of an assertion statement: `expect(..).toBe(..)`, `assert.ok(..)`.
fn assertion<'a>(statement: &'a Statement<'a>) -> Option<&'a CallExpression<'a>> {
    let Statement::ExpressionStatement(only) = statement else {
        return None;
    };
    let call = match unwrapped(&only.expression) {
        Expression::AwaitExpression(awaited) => unwrapped(&awaited.argument),
        other => other,
    };
    let Expression::CallExpression(call) = call else {
        return None;
    };
    let is_assert = |callee: &Expression<'_>| matches!(callee, Expression::Identifier(name) if name.name == "assert");
    let asserts = is_assert(&call.callee)
        || matches!(&call.callee, Expression::StaticMemberExpression(member) if is_assert(&member.object));
    (asserts || facts::is_matcher(&call.callee)).then_some(call)
}

/// Whether an argument of the call, or of one earlier in its chain, starts at
/// `at`.
fn observes_at(callee: &Expression<'_>, arguments: &[Argument<'_>], at: u32) -> bool {
    if arguments.iter().any(|given| given.span().start == at) {
        return true;
    }
    match callee {
        Expression::CallExpression(inner) => observes_at(&inner.callee, &inner.arguments, at),
        other => other
            .as_member_expression()
            .is_some_and(|member| observes_at(member.object(), &[], at)),
    }
}

/// The methods besides `push` and `unshift` that change the array they are
/// called on.
pub(super) fn rewrites_an_array(method: &str) -> bool {
    matches!(
        method,
        "pop" | "shift" | "splice" | "sort" | "reverse" | "fill"
    )
}

pub(super) fn changes_an_array(method: &str) -> bool {
    matches!(method, "push" | "pop" | "shift" | "unshift" | "splice")
}

/// `holder.name = value`.
pub(super) fn change<'a>(holder: &Instance<'a>, name: String, value: Value<'a>) -> Option<()> {
    if name.starts_with("__") || classes::has_method(holder.class, &name) || value.may_change()? {
        return None;
    }
    value.fits(2)?;
    let mut members = holder.members.borrow_mut();
    budget::spend_names(members.len())?;
    match members.iter_mut().find(|(known, _)| *known == name) {
        Some(slot) => slot.1 = value,
        None => members.push((name, value)),
    }
    Some(())
}

/// `holder.field[name] = value` on an array or object nothing else holds.
fn change_item<'a>(
    holder: &Instance<'a>,
    field: &str,
    name: String,
    value: Value<'a>,
) -> Option<()> {
    if value.may_change()? {
        return None;
    }
    value.fits(2)?;
    let mut members = holder.members.borrow_mut();
    let (_, held) = members.iter_mut().find(|(known, _)| known == field)?;
    match held {
        Value::Obj(inner) if !name.starts_with("__") => {
            let inner = Rc::get_mut(inner)?;
            budget::spend_names(inner.len())?;
            match inner.iter_mut().find(|(known, _)| *known == name) {
                Some(slot) => slot.1 = value,
                None => inner.push((name, value)),
            }
        }
        Value::Arr(items) => {
            let items = Rc::get_mut(items)?;
            match (array_place(&name), value) {
                (Some(at), value) if at == items.len() => items.push(value),
                (Some(at), value) => *items.get_mut(at)? = value,
                // `this.items.length = 0`
                (None, Value::Num(0.0)) if name == "length" => items.clear(),
                _ => return None,
            }
        }
        _ => return None,
    }
    Some(())
}

/// `holder.field.push(..args)` and its like, on an array nothing else holds.
pub(super) fn change_array<'a>(
    holder: &Instance<'a>,
    field: &str,
    method: &str,
    args: Vec<Value<'a>>,
) -> Option<Value<'a>> {
    for value in &args {
        value.fits(2)?;
        if value.may_change()? {
            return None;
        }
    }
    let mut members = holder.members.borrow_mut();
    let (_, held) = members.iter_mut().find(|(known, _)| known == field)?;
    let Value::Arr(items) = held else {
        return None;
    };
    change_items(Rc::get_mut(items)?, method, args)
}

/// `items.push(..args)` and its like, with what the call returns.
fn change_items<'a>(
    items: &mut Vec<Value<'a>>,
    method: &str,
    args: Vec<Value<'a>>,
) -> Option<Value<'a>> {
    budget::spend(1 + items.len() / 16)?;
    let taken = |item: Option<Value<'a>>| Some(item.map_or(Value::Undefined, Value::filled));
    match method {
        "push" => items.extend(args),
        "unshift" => {
            items.splice(0..0, args);
        }
        "pop" => return taken(items.pop()),
        "shift" => return taken((!items.is_empty()).then(|| items.remove(0))),
        "splice" => {
            let place = |value: &Value<'a>| match value {
                Value::Num(at) if *at >= 0.0 && at.fract().abs() < f64::EPSILON => {
                    Some(super::super::values::whole(*at).min(items.len()))
                }
                _ => None,
            };
            let from = place(args.first()?)?;
            let count = match args.get(1) {
                Some(count) => place(count)?,
                None => items.len(),
            };
            let to = from.saturating_add(count).min(items.len());
            let removed = items.splice(from..to, args.into_iter().skip(2)).collect();
            return Value::array(removed);
        }
        _ => return None,
    }
    Some(Value::Num(items.len() as f64))
}
