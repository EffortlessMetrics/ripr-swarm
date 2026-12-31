//! Runs one version of the owner, and the expression an assertion observes,
//! over literal values.
//!
//! The reader has no notion of a failure it can describe: whatever it does
//! not model (a package, a class that extends another, a write to module
//! state) is `None`, and the caller keeps its verdict.

use super::budget;
use super::builtins;
use super::collections;
use super::pattern::Pattern;
use super::values::{BARE, Func, Role, TEXT_LIMIT, Value, builtin, prototype_of, text};
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use std::collections::BTreeSet;
use std::rc::Rc;

pub(super) mod classes;
pub(super) mod order;

use order::Order;

/// Expressions inside one another, a recursive call included.
const NESTING: usize = 200;

#[derive(Clone)]
pub(super) enum Binding<'a> {
    Value(Value<'a>),
    /// A `const` whose initializer has not been needed yet.
    Pending(&'a Expression<'a>),
    /// One name of `const { size, at: { x } } = initializer`.
    Part(&'a BindingPattern<'a>, &'a Expression<'a>),
    /// A function declaration.
    Function(&'a Function<'a>),
    /// A class the reader can make objects of.
    Class(&'a Class<'a>),
    /// A named import: the frame of the module and the name it exports.
    Import(usize, &'a str),
    /// `import * as sizes`: the frame of the module.
    Module(usize),
    /// A name the reader does not follow: a package, a parameter of the test
    /// callback, a `let` something assigns.
    Unread,
}

struct Frame<'a> {
    names: Vec<(&'a str, Binding<'a>)>,
    parent: Option<usize>,
    /// Module or test-scope state, or a finished call's: never written.
    lasting: bool,
    exports: Vec<Export<'a>>,
    /// Names the setup of a test file writes anew before each test.
    resets: Vec<&'a str>,
}

/// What a module hands out.
pub(super) enum Export<'a> {
    /// The exported name and the module's own name for it.
    Own(&'a str, &'a str),
    /// `export { a as b } from "./c"`: the name, the frame, its name there.
    From(&'a str, usize, &'a str),
    /// `export * from "./c"`.
    Star(usize),
}

/// How a statement ended.
enum Flow<'a> {
    Next,
    Return(Value<'a>),
    Break,
    Continue,
}

pub(super) struct Run<'a> {
    frames: Vec<Frame<'a>>,
    nesting: usize,
    /// The owner's body; the arguments of each call made from outside it are
    /// recorded.
    owner: Option<&'a FunctionBody<'a>>,
    in_owner: bool,
    /// Whether an `async` function around the last `throw` turned it into a
    /// promise that rejects.
    pub(super) rejects: bool,
    /// The call from outside that is running, and how many began.
    outer_call: Option<usize>,
    outer_calls: usize,
    /// How many symbols `Symbol()` made.
    symbols: usize,
    pub(super) owner_calls: Vec<Vec<Value<'a>>>,
    /// How many of a call's arguments went to the constructor of the object
    /// the owner is a method of.
    pub(super) owner_receivers: Vec<usize>,
    /// What a `throw` on the way out carries, from the statement to the
    /// handler or to the end of the call.
    thrown: Option<Value<'a>>,
    /// The changed statement, and whether it ran.
    pub(super) changed: Option<oxc_span::Span>,
    pub(super) changed_ran: bool,
    /// Whether a loop statement ran. The credit reading leaves loops out.
    pub(super) looped: bool,
    /// The reading went on where the test may not.
    pub(super) unsure: bool,
    /// Built-in globals the run read.
    pub(super) globals: BTreeSet<&'static str>,
    /// Module or test `const`s that hold an array or an object.
    pub(super) shared: BTreeSet<(usize, &'a str)>,
    /// One of them holds another array or object, which other code of the file
    /// can hand out and a test can then write.
    pub(super) shared_holds_more: bool,
    /// The same for the arrays and objects that an object of a class holds and
    /// its class keeps to itself: the file, the name and the member.
    pub(super) kept_inside: BTreeSet<(usize, &'a str, String)>,
    /// What `Object.freeze` was given. A write needs an object that nothing
    /// else holds, so one that is kept here takes none: it throws.
    frozen: Vec<Value<'a>>,
    /// The initializers that were read to the end, each with its file.
    pub(super) initializers: BTreeSet<(usize, u32, u32)>,
    /// The conditions of the test file that were read and only decide whether
    /// an assertion runs.
    pub(super) conditions: BTreeSet<(u32, u32)>,
    /// The part of `shared` that holds an object of a class: a call on it
    /// that stands alone (`order.close();`) may change what it holds.
    pub(super) instances: BTreeSet<(usize, &'a str)>,
    /// Where the call stands whose result is awaited or returned at once.
    settled_call: Option<u32>,
    /// The call about to run is that one.
    settles: bool,
    /// Whether an `await` ran since the innermost loose call began.
    awaited: bool,
    /// What only an owner of a class whose objects change needs.
    pub(super) order: Order<'a>,
}

impl<'a> Run<'a> {
    pub(super) fn new() -> Self {
        Self {
            frames: Vec::new(),
            nesting: 0,
            owner: None,
            in_owner: false,
            outer_call: None,
            outer_calls: 0,
            symbols: 0,
            looped: false,
            unsure: false,
            owner_calls: Vec::new(),
            owner_receivers: Vec::new(),
            thrown: None,
            rejects: false,
            changed: None,
            changed_ran: false,
            globals: BTreeSet::new(),
            shared: BTreeSet::new(),
            shared_holds_more: false,
            kept_inside: BTreeSet::new(),
            frozen: Vec::new(),
            initializers: BTreeSet::new(),
            conditions: BTreeSet::new(),
            instances: BTreeSet::new(),
            settled_call: None,
            settles: false,
            awaited: false,
            order: Order::default(),
        }
    }

    pub(super) fn frame(
        &mut self,
        parent: Option<usize>,
        lasting: bool,
        names: Vec<(&'a str, Binding<'a>)>,
    ) -> usize {
        self.frames.push(Frame {
            names,
            parent,
            lasting,
            exports: Vec::new(),
            resets: Vec::new(),
        });
        self.frames.len() - 1
    }

    /// Adds what another module supplies to the module in `frame`.
    pub(super) fn link_module(
        &mut self,
        frame: usize,
        names: Vec<(&'a str, Binding<'a>)>,
        exports: Vec<Export<'a>>,
    ) -> Option<()> {
        let frame = self.frames.get_mut(frame)?;
        frame.names.extend(names);
        frame.exports = exports;
        Some(())
    }

    /// The names the scope in `frame` holds.
    pub(super) fn names_of(&self, frame: usize) -> Vec<(&'a str, Binding<'a>)> {
        self.frames
            .get(frame)
            .map(|scope| scope.names.clone())
            .unwrap_or_default()
    }

    /// The value the module in `frame` exports as `name`.
    fn exported(&mut self, frame: usize, name: &str, depth: usize) -> Option<Value<'a>> {
        budget::spend(1)?;
        if depth > 8 {
            return None;
        }
        let mut own = None;
        let mut elsewhere = Vec::new();
        for export in &self.frames.get(frame)?.exports {
            match export {
                Export::Own(exported, local) if *exported == name => own = Some(*local),
                Export::From(exported, from, there) if *exported == name => {
                    let (from, there) = (*from, *there);
                    return self.exported(from, there, depth + 1);
                }
                Export::Star(from) if name != "default" => elsewhere.push(*from),
                _ => {}
            }
        }
        if let Some(local) = own {
            return self.read(local, frame);
        }
        elsewhere
            .into_iter()
            .find_map(|from| self.exported(from, name, depth + 1))
    }

    /// Reads the owner `name` of the module in `frame`, or the class with the
    /// owner `member`, and starts recording the owner's calls.
    pub(super) fn follow_owner(
        &mut self,
        name: &'a str,
        member: Option<&str>,
        frame: usize,
    ) -> Option<Value<'a>> {
        let owner = match self.class_named(name, frame) {
            Some((class, around)) => {
                self.order.stateful = !self.is_steady(class);
                Value::Class(class, around)
            }
            None => self.read(name, frame)?,
        };
        self.owner = Some(match (&owner, member) {
            (Value::Func(function), None) => function.body,
            (Value::Class(class, _), Some(member)) => {
                let own = classes::member_of(class, member, false)
                    .or_else(|| classes::member_of(class, member, true))?;
                own.value.body.as_ref()?
            }
            _ => return None,
        });
        Some(owner)
    }

    /// Tells the probe inputs from the calls of the tests.
    pub(super) fn start_probes(&mut self) {
        // The probes of one version get what calls in the other one made.
        self.outer_calls += 1 << 32;
    }

    /// `Symbol(name)`: a new one each time. Two versions could count those a
    /// call makes differently, so only one made outside a call is read.
    pub(super) fn new_symbol(&mut self, name: &Value<'a>) -> Option<Value<'a>> {
        if self.outer_call.is_some() {
            return None;
        }
        let name = match name {
            Value::Undefined => String::new(),
            name => name.to_text()?,
        };
        self.symbols += 1;
        let place = self.symbols;
        Some(Value::Symbol(Rc::from(format!("\u{1}{place}:{name}"))))
    }

    /// The call from outside that is running.
    pub(super) fn outer_call(&self) -> Option<usize> {
        self.outer_call
    }

    /// What calling `callee` comes to: its value, or what it throws.
    pub(super) fn outcome(
        &mut self,
        callee: &Value<'a>,
        args: Vec<Value<'a>>,
    ) -> Option<Value<'a>> {
        self.thrown = None;
        self.rejects = false;
        self.call(callee, args).or_else(|| self.thrown.take())
    }

    fn find(&self, name: &str, frame: usize) -> Option<(usize, usize)> {
        let mut at = Some(frame);
        while let Some(frame) = at {
            let scope = self.frames.get(frame)?;
            // The last entry wins: a declaration replaces the placeholder.
            if let Some(slot) = scope.names.iter().rposition(|(known, _)| *known == name) {
                return Some((frame, slot));
            }
            at = scope.parent;
        }
        None
    }

    /// The outermost frame around `frame`: the one of its file.
    fn file_frame(&self, mut frame: usize) -> usize {
        while let Some(parent) = self.frames.get(frame).and_then(|scope| scope.parent) {
            frame = parent;
        }
        frame
    }

    /// Gives the name `declared` of `frame` another binding.
    fn set_name(&mut self, frame: usize, declared: &str, binding: Binding<'a>) {
        let names = self.frames.get_mut(frame).map(|scope| &mut scope.names);
        let slot = names.and_then(|names| names.iter_mut().rfind(|(name, _)| *name == declared));
        if let Some((_, held)) = slot {
            *held = binding;
        }
    }

    /// The frame the next scope gets.
    pub(super) fn next_frame(&self) -> usize {
        self.frames.len()
    }

    fn read(&mut self, name: &'a str, frame: usize) -> Option<Value<'a>> {
        let Some((at, slot)) = self.find(name, frame) else {
            return match name {
                "undefined" => Some(Value::Undefined),
                "NaN" => Some(Value::Num(f64::NAN)),
                "Infinity" => Some(Value::Num(f64::INFINITY)),
                _ => {
                    let path = builtin(name)?;
                    self.globals.insert(path);
                    Some(Value::Builtin(path))
                }
            };
        };
        let scope = self.frames.get(at)?;
        // Each test gets its own value for a name its setup writes.
        let lasting = scope.lasting && !scope.resets.contains(&name);
        let value = match scope.names.get(slot)?.1.clone() {
            Binding::Value(value) => value,
            // Only a member of a whole module is a value here.
            Binding::Unread | Binding::Module(_) => return None,
            Binding::Import(module, exported) => return self.exported(module, exported, 0),
            Binding::Function(function) => self.function(function, at)?,
            Binding::Class(class) => {
                if !self.order.running && !self.is_steady(class) {
                    return None;
                }
                Value::Class(class, at)
            }
            Binding::Pending(initializer) => {
                // An initializer that reads itself finds no value.
                self.frames.get_mut(at)?.names.get_mut(slot)?.1 = Binding::Unread;
                // The scope around a call made it, not the call.
                let outer = self.outer_call.take();
                let running = std::mem::take(&mut self.order.running);
                let value = self.value(initializer, at);
                self.outer_call = outer;
                self.order.running = running;
                let value = value?;
                let written = initializer.span();
                let place = (self.file_frame(at), written.start, written.end);
                self.initializers.insert(place);
                self.frames.get_mut(at)?.names.get_mut(slot)?.1 = Binding::Value(value.clone());
                value
            }
            Binding::Part(pattern, initializer) => {
                // Each name runs the initializer anew, so it must leave
                // nothing behind.
                if self.order.stateful {
                    return None;
                }
                for declared in pattern.get_binding_identifiers() {
                    self.set_name(at, declared.name.as_str(), Binding::Unread);
                }
                let outer = self.outer_call.take();
                let parts = self.frame(Some(at), false, Vec::new());
                let bound = self
                    .value(initializer, at)
                    .and_then(|value| self.bind(pattern, value, parts));
                self.outer_call = outer;
                bound?;
                let written = initializer.span();
                let place = (self.file_frame(at), written.start, written.end);
                self.initializers.insert(place);
                for (declared, part) in self.frames.get(parts)?.names.clone() {
                    self.set_name(at, declared, part);
                }
                match self.frames.get(at)?.names.get(slot)?.1.clone() {
                    Binding::Value(value) => value,
                    _ => return None,
                }
            }
        };
        if lasting
            && matches!(
                value,
                Value::Arr(_) | Value::Obj(_) | Value::Keyed(_) | Value::Instance(_)
            )
        {
            let place = (self.file_frame(at), name);
            self.shared.insert(place);
            if let Value::Instance(instance) = &value {
                for (member, held) in instance.members.borrow().iter() {
                    if held.holds_a_reference() || classes::hands_out(instance.class, member, held)
                    {
                        self.shared_holds_more = true;
                    } else if held.has_identity() {
                        self.kept_inside.insert((place.0, name, member.clone()));
                    }
                }
            } else {
                self.shared_holds_more |= value.holds_a_changing_part();
            }
            if matches!(value, Value::Instance(_)) {
                self.instances.insert(place);
            }
        }
        Some(value)
    }

    pub(super) fn function(&self, function: &'a Function<'a>, frame: usize) -> Option<Value<'a>> {
        Some(Value::Func(Rc::new(Func {
            params: &function.params,
            body: function.body.as_ref()?,
            expression: false,
            is_async: function.r#async,
            generator: function.generator,
            role: Role::Plain,
            frame,
        })))
    }

    pub(super) fn call(&mut self, callee: &Value<'a>, args: Vec<Value<'a>>) -> Option<Value<'a>> {
        budget::spend(1)?;
        let function = match callee {
            Value::Func(function) => function.clone(),
            Value::Builtin(path) => return builtins::call_builtin(self, path, &args),
            _ => return None,
        };
        // The call runs nothing yet, and what it gives is not run through.
        if function.generator {
            let class = if function.is_async {
                "AsyncGenerator"
            } else {
                "Generator"
            };
            return Some(Value::Host(class));
        }
        let is_owner = self
            .owner
            .is_some_and(|owner| std::ptr::eq(owner, function.body));
        if is_owner && !self.in_owner {
            let mut given = self.receiver_input(&function);
            self.note_receiver(&function);
            self.owner_receivers.push(given.len());
            given.extend(args.iter().cloned());
            self.owner_calls.push(given);
        }
        let outer = self.in_owner;
        self.in_owner |= is_owner;
        let settled = std::mem::take(&mut self.settles);
        let awaited = std::mem::take(&mut self.awaited);
        let first = self.frames.len();
        let around = self.outer_call;
        if around.is_none() {
            self.outer_calls += 1;
            self.outer_call = Some(self.outer_calls);
        }
        let result = self.body(&function, args);
        self.outer_call = around;
        // What the call leaves to a closure outlives it: a later call that
        // writes there (`get: () => i++`) depends on the calls before it.
        budget::spend((self.frames.len() - first) / 16)?;
        for frame in self.frames.iter_mut().skip(first) {
            frame.lasting = true;
        }
        self.in_owner = outer;
        self.rejects |= function.is_async && result.is_none() && self.thrown.is_some();
        // `later(); if (size < 10)`: what follows an `await` in there runs
        // after the caller's next lines, not before them.
        if function.is_async && self.awaited && (outer || self.order.running) && !settled {
            return None;
        }
        self.awaited |= awaited;
        let value = result?;
        Some(
            if function.is_async && !matches!(value, Value::Promise(_)) {
                Value::Promise(Rc::new(value))
            } else {
                value
            },
        )
    }

    fn body(&mut self, function: &Func<'a>, args: Vec<Value<'a>>) -> Option<Value<'a>> {
        // An arrow function sees the `arguments` and the `this` around it.
        let mut given = Vec::new();
        if function.role != Role::Arrow {
            let all = Value::Args(Rc::new(args.clone()));
            given.push(("arguments", Binding::Value(all)));
        }
        if function.role == Role::Plain {
            given.push(("this", Binding::Unread));
        }
        let frame = self.frame(Some(function.frame), false, given);
        let mut args = args.into_iter();
        for parameter in &function.params.items {
            let given = args.next().unwrap_or(Value::Undefined);
            let given = match (&given, &parameter.initializer) {
                (Value::Undefined, Some(initializer)) => self.value(initializer, frame)?,
                _ => given,
            };
            if function.role == Role::Constructor && classes::is_member(parameter) {
                let name = parameter.pattern.get_identifier_name()?.to_string();
                given.fits(1)?;
                self.write_member("this", name, given.clone(), frame)?;
            }
            self.bind(&parameter.pattern, given, frame)?;
        }
        if let Some(rest) = &function.params.rest {
            self.bind(&rest.rest.argument, Value::array(args.collect())?, frame)?;
        }
        if function.expression {
            let [Statement::ExpressionStatement(only)] = function.body.statements.as_slice() else {
                return None;
            };
            return self.value(&only.expression, frame);
        }
        match self.block(&function.body.statements, frame)? {
            Flow::Next => Some(Value::Undefined),
            Flow::Return(value) => Some(value),
            Flow::Break | Flow::Continue => None,
        }
    }

    /// Gives every name in `pattern` its part of `value`.
    pub(super) fn bind(
        &mut self,
        pattern: &'a BindingPattern<'a>,
        value: Value<'a>,
        frame: usize,
    ) -> Option<()> {
        budget::spend(1)?;
        match pattern {
            BindingPattern::BindingIdentifier(name) => {
                let name = name.name.as_str();
                self.frames
                    .get_mut(frame)?
                    .names
                    .push((name, Binding::Value(value)));
            }
            BindingPattern::AssignmentPattern(with_default) => {
                let value = match value {
                    Value::Undefined => self.value(&with_default.right, frame)?,
                    given => given,
                };
                self.bind(&with_default.left, value, frame)?;
            }
            BindingPattern::ObjectPattern(object) => {
                let mut taken = Vec::new();
                for property in &object.properties {
                    let name = self.key(&property.key, property.computed, frame)?;
                    let part = self.member(&value, &name)?;
                    taken.push(name);
                    self.bind(&property.value, part, frame)?;
                }
                if let Some(rest) = &object.rest {
                    let Value::Obj(members) = &value else {
                        return None;
                    };
                    let rest_of = members
                        .iter()
                        .filter(|(name, _)| !taken.contains(name) && name != BARE)
                        .cloned()
                        .collect();
                    self.bind(&rest.argument, Value::object(rest_of)?, frame)?;
                }
            }
            BindingPattern::ArrayPattern(array) => {
                let items = value.iterated()?;
                for (at, element) in array.elements.iter().enumerate() {
                    if let Some(element) = element {
                        let part = items.get(at).cloned().unwrap_or(Value::Undefined);
                        self.bind(element, part, frame)?;
                    }
                }
                if let Some(rest) = &array.rest {
                    let from = array.elements.len().min(items.len());
                    self.bind(
                        &rest.argument,
                        Value::array(items.get(from..)?.to_vec())?,
                        frame,
                    )?;
                }
            }
        }
        Some(())
    }

    fn block(&mut self, statements: &'a [Statement<'a>], frame: usize) -> Option<Flow<'a>> {
        // Names the block declares hide the outer ones from its first line.
        let declared = declared_names(statements);
        for (name, binding) in declared {
            let binding = match binding {
                Binding::Function(function) => Binding::Function(function),
                _ => Binding::Unread,
            };
            self.frames.get_mut(frame)?.names.push((name, binding));
        }
        for statement in statements {
            match self.statement(statement, frame)? {
                Flow::Next => {}
                ended => return Some(ended),
            }
        }
        Some(Flow::Next)
    }

    fn statement(&mut self, statement: &'a Statement<'a>, frame: usize) -> Option<Flow<'a>> {
        budget::spend(1)?;
        self.changed_ran |= self.changed == Some(statement.span());
        match statement {
            Statement::ExpressionStatement(expression) => {
                self.value(&expression.expression, frame)?;
            }
            Statement::ReturnStatement(returned) => {
                return Some(Flow::Return(match &returned.argument {
                    Some(argument) => {
                        self.settle(argument);
                        self.value(argument, frame)?
                    }
                    None => Value::Undefined,
                }));
            }
            Statement::VariableDeclaration(declaration) => self.declare(declaration, frame)?,
            Statement::IfStatement(branch) => {
                let taken = if self.value(&branch.test, frame)?.truthy() {
                    Some(&branch.consequent)
                } else {
                    branch.alternate.as_ref()
                };
                if let Some(taken) = taken {
                    let inner = self.frame(Some(frame), false, Vec::new());
                    return self.statement(taken, inner);
                }
            }
            Statement::BlockStatement(block) => {
                let inner = self.frame(Some(frame), false, Vec::new());
                return self.block(&block.body, inner);
            }
            Statement::ForOfStatement(each) if !each.r#await => {
                self.looped = true;
                // JavaScript also visits what the body adds to the list. `over`
                // keeps hold of it, so such a write ends the reading: `grow`
                // changes only a list nothing else holds.
                let over = self.value(&each.right, frame)?;
                let items = over.iterated()?;
                let writes = match &over {
                    Value::Keyed(over) => over.writes(),
                    _ => 0,
                };
                let ForStatementLeft::VariableDeclaration(left) = &each.left else {
                    return None;
                };
                let [declarator] = left.declarations.as_slice() else {
                    return None;
                };
                for item in items.iter() {
                    let inner = self.frame(Some(frame), false, Vec::new());
                    self.bind(&declarator.id, item.clone(), inner)?;
                    match self.statement(&each.body, inner)? {
                        Flow::Break => break,
                        Flow::Return(value) => return Some(Flow::Return(value)),
                        Flow::Next | Flow::Continue => {}
                    }
                    // A write on the way may change the rest.
                    let is_same = match &over {
                        Value::Keyed(over) => over.writes() == writes,
                        Value::Iterated(over) => over.is_current(),
                        _ => true,
                    };
                    if !is_same {
                        return None;
                    }
                }
            }
            Statement::ForStatement(counted) => {
                self.looped = true;
                let head = self.frame(Some(frame), false, Vec::new());
                match &counted.init {
                    Some(ForStatementInit::VariableDeclaration(declaration)) => {
                        self.declare(declaration, head)?;
                    }
                    Some(init) => {
                        self.value(init.as_expression()?, head)?;
                    }
                    None => {}
                }
                let mut round = self.round(head)?;
                loop {
                    if let Some(test) = &counted.test
                        && !self.value(test, round)?.truthy()
                    {
                        break;
                    }
                    match self.statement(&counted.body, round)? {
                        Flow::Break => break,
                        Flow::Return(value) => return Some(Flow::Return(value)),
                        Flow::Next | Flow::Continue => {}
                    }
                    round = self.round(round)?;
                    if let Some(update) = &counted.update {
                        self.value(update, round)?;
                    }
                }
            }
            Statement::WhileStatement(repeated) => {
                self.looped = true;
                while self.value(&repeated.test, frame)?.truthy() {
                    match self.statement(&repeated.body, frame)? {
                        Flow::Break => break,
                        Flow::Return(value) => return Some(Flow::Return(value)),
                        Flow::Next | Flow::Continue => {}
                    }
                }
            }
            Statement::SwitchStatement(switch) => {
                let subject = self.value(&switch.discriminant, frame)?;
                let inner = self.frame(Some(frame), false, Vec::new());
                let mut from = None;
                for (at, case) in switch.cases.iter().enumerate() {
                    if let Some(test) = &case.test
                        && self.value(test, inner)?.strictly_equals(&subject)?
                    {
                        from = Some(at);
                        break;
                    }
                }
                let from =
                    from.or_else(|| switch.cases.iter().position(|case| case.test.is_none()));
                for case in from
                    .and_then(|from| switch.cases.get(from..))
                    .unwrap_or(&[])
                {
                    match self.block(&case.consequent, inner)? {
                        Flow::Next => {}
                        Flow::Break => break,
                        ended => return Some(ended),
                    }
                }
            }
            Statement::TryStatement(attempt) => {
                let mut ended = self.attempt(attempt, frame);
                if let Some(last) = &attempt.finalizer {
                    // Without a `throw` the reader met something it cannot
                    // follow.
                    if ended.is_none() && self.thrown.is_none() {
                        return None;
                    }
                    let thrown = self.thrown.take();
                    let inner = self.frame(Some(frame), false, Vec::new());
                    match self.block(&last.body, inner)? {
                        Flow::Next => self.thrown = thrown,
                        instead => ended = Some(instead),
                    }
                }
                return ended;
            }
            Statement::ThrowStatement(throw) => {
                let (class, given) = match unwrapped(&throw.argument) {
                    Expression::NewExpression(new) => {
                        let Expression::Identifier(class) = &new.callee else {
                            return None;
                        };
                        let given = self.arguments(&new.arguments, frame)?;
                        (class.name.to_string(), given)
                    }
                    other => (String::new(), vec![self.value(other, frame)?]),
                };
                self.thrown = Some(Value::Thrown(Rc::new((class, given))));
                return None;
            }
            Statement::BreakStatement(jump) if jump.label.is_none() => return Some(Flow::Break),
            Statement::ContinueStatement(jump) if jump.label.is_none() => {
                return Some(Flow::Continue);
            }
            Statement::FunctionDeclaration(_)
            | Statement::EmptyStatement(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_) => {}
            _ => return None,
        }
        Some(Flow::Next)
    }

    /// `try { .. } catch { .. }`, without its `finally`.
    fn attempt(&mut self, attempt: &'a TryStatement<'a>, frame: usize) -> Option<Flow<'a>> {
        let inner = self.frame(Some(frame), false, Vec::new());
        self.thrown = None;
        if let Some(ended) = self.block(&attempt.block.body, inner) {
            return Some(ended);
        }
        let handler = attempt.handler.as_ref()?;
        // Without a `throw` the reader met something it cannot follow.
        self.thrown.take()?;
        let inner = self.frame(Some(frame), false, Vec::new());
        if let Some(error) = &handler.param {
            for name in error.pattern.get_binding_identifiers() {
                let unread = (name.name.as_str(), Binding::Unread);
                self.frames.get_mut(inner)?.names.push(unread);
            }
        }
        self.block(&handler.body.body, inner)
    }

    /// The next round of a `for` has variables of its own, so a function made
    /// in one round keeps what that round had.
    fn round(&mut self, before: usize) -> Option<usize> {
        let scope = self.frames.get(before)?;
        let (names, parent) = (scope.names.clone(), scope.parent);
        budget::spend(names.len())?;
        Some(self.frame(parent, false, names))
    }

    fn declare(&mut self, declaration: &'a VariableDeclaration<'a>, frame: usize) -> Option<()> {
        if declaration.kind.is_var() {
            return None;
        }
        for declarator in &declaration.declarations {
            let value = match &declarator.init {
                Some(init) => self.value(init, frame)?,
                None => Value::Undefined,
            };
            self.bind(&declarator.id, value, frame)?;
        }
        Some(())
    }

    pub(super) fn value(
        &mut self,
        expression: &'a Expression<'a>,
        frame: usize,
    ) -> Option<Value<'a>> {
        budget::spend(1)?;
        if self.nesting >= NESTING {
            return None;
        }
        self.nesting += 1;
        let value = self.read_expression(expression, frame);
        self.nesting -= 1;
        value
    }

    fn read_expression(
        &mut self,
        expression: &'a Expression<'a>,
        frame: usize,
    ) -> Option<Value<'a>> {
        match expression {
            Expression::ParenthesizedExpression(inner) => self.value(&inner.expression, frame),
            Expression::TSAsExpression(inner) => self.value(&inner.expression, frame),
            Expression::TSSatisfiesExpression(inner) => self.value(&inner.expression, frame),
            Expression::TSNonNullExpression(inner) => self.value(&inner.expression, frame),
            Expression::TSTypeAssertion(inner) => self.value(&inner.expression, frame),
            Expression::NumericLiteral(literal) => Some(Value::Num(literal.value)),
            Expression::StringLiteral(literal) => text(literal.value.as_str()),
            Expression::BigIntLiteral(literal) => {
                literal.value.as_str().parse().ok().map(Value::Big)
            }
            Expression::BooleanLiteral(literal) => Some(Value::Bool(literal.value)),
            Expression::NullLiteral(_) => Some(Value::Null),
            Expression::RegExpLiteral(literal) => {
                let raw = literal.raw.as_ref()?.as_str();
                let (_, flags) = raw.rsplit_once('/')?;
                // Read again each time the code gets here.
                budget::spend(raw.len())?;
                let pattern = Pattern::parse(literal.regex.pattern.text.as_str(), flags)?;
                Some(Value::Regex(Rc::new(pattern)))
            }
            Expression::Identifier(name) => self.read(name.name.as_str(), frame),
            Expression::ThisExpression(_) => self.read("this", frame),
            Expression::TemplateLiteral(template) => {
                let mut whole = String::new();
                for (at, quasi) in template.quasis.iter().enumerate() {
                    whole.push_str(quasi.value.cooked.as_ref()?.as_str());
                    if let Some(inserted) = template.expressions.get(at) {
                        whole.push_str(&self.value(inserted, frame)?.to_text()?);
                        if whole.len() > TEXT_LIMIT {
                            return None;
                        }
                    }
                }
                text(whole)
            }
            // String.raw`\d`: the text as it is written.
            Expression::TaggedTemplateExpression(tagged) => {
                let raw = unwrapped(&tagged.tag).as_member_expression()?;
                let Value::Builtin("String") = self.value(raw.object(), frame)? else {
                    return None;
                };
                let [only] = tagged.quasi.quasis.as_slice() else {
                    return None;
                };
                (raw.static_property_name()? == "raw")
                    .then(|| text(only.value.raw.as_str()))
                    .flatten()
            }
            Expression::ArrayExpression(array) => {
                let mut items = Vec::new();
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            items.extend(self.spread(&spread.argument, frame)?);
                        }
                        ArrayExpressionElement::Elision(_) => items.push(Value::Hole),
                        element => items.push(self.value(element.as_expression()?, frame)?),
                    }
                }
                Value::array(items)
            }
            Expression::ObjectExpression(object) => self.object(object, frame),
            Expression::ArrowFunctionExpression(arrow) => Some(Value::Func(Rc::new(Func {
                params: &arrow.params,
                body: &arrow.body,
                expression: arrow.expression,
                is_async: arrow.r#async,
                generator: false,
                role: Role::Arrow,
                frame,
            }))),
            // A named function expression can also call itself by that name.
            Expression::FunctionExpression(function) if function.id.is_none() => {
                self.function(function, frame)
            }
            Expression::NewExpression(new) => {
                let Expression::Identifier(class) = &new.callee else {
                    return None;
                };
                // A class of the file hides the built-in of the same name.
                if self.find(class.name.as_str(), frame).is_some() {
                    let Value::Class(class, around) = self.read(class.name.as_str(), frame)? else {
                        return None;
                    };
                    let args = self.arguments(&new.arguments, frame)?;
                    return self.construct(class, around, args);
                }
                let args = self.arguments(&new.arguments, frame)?;
                let (name, value) = builtins::constructed(self, class.name.as_str(), &args)?;
                self.globals.insert(name);
                Some(value)
            }
            Expression::UnaryExpression(unary) => self.unary(unary, frame),
            Expression::BinaryExpression(binary) => {
                let left = self.value(&binary.left, frame)?;
                let right = self.value(&binary.right, frame)?;
                binary_value(binary.operator, &left, &right)
            }
            Expression::LogicalExpression(logical) => {
                let left = self.value(&logical.left, frame)?;
                if keeps_left(logical.operator, &left) {
                    Some(left)
                } else {
                    self.value(&logical.right, frame)
                }
            }
            Expression::ConditionalExpression(choice) => {
                if self.value(&choice.test, frame)?.truthy() {
                    self.value(&choice.consequent, frame)
                } else {
                    self.value(&choice.alternate, frame)
                }
            }
            Expression::AwaitExpression(awaited) => {
                self.settle(&awaited.argument);
                let value = self.value(&awaited.argument, frame)?;
                self.awaited = true;
                Some(match value {
                    Value::Promise(value) => (*value).clone(),
                    Value::Host("Promise") => return None,
                    value => value,
                })
            }
            Expression::AssignmentExpression(assignment) => self.assign(assignment, frame),
            Expression::UpdateExpression(update) => {
                let step = if update.operator == UpdateOperator::Increment {
                    1.0
                } else {
                    -1.0
                };
                let (before, after) =
                    if let SimpleAssignmentTarget::AssignmentTargetIdentifier(name) =
                        &update.argument
                    {
                        let name = name.name.as_str();
                        let Value::Num(before) = self.read(name, frame)? else {
                            return None;
                        };
                        self.write(name, Value::Num(before + step), frame)?;
                        (before, before + step)
                    } else {
                        let member = update.argument.as_member_expression()?;
                        let holder = self.written_place(member, frame)?;
                        let name = self.member_name(member, frame)?;
                        let Value::Num(before) = self.held_at(&holder, &name, frame)? else {
                            return None;
                        };
                        self.write_at(&holder, name, Value::Num(before + step), frame)?;
                        (before, before + step)
                    };
                Some(Value::Num(if update.prefix { after } else { before }))
            }
            // The outer `Option` is the reader's; the inner one is a chain
            // cut short by `?.`.
            Expression::ChainExpression(chain) => Some(
                match &chain.expression {
                    ChainElement::CallExpression(call) => self.call_expression(call, frame)?,
                    ChainElement::TSNonNullExpression(inner) => {
                        self.link(&inner.expression, frame)?
                    }
                    member => self.member_expression(member.as_member_expression()?, frame)?,
                }
                .unwrap_or(Value::Undefined),
            ),
            Expression::CallExpression(call) => self.call_expression(call, frame)?,
            Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::PrivateFieldExpression(_) => {
                self.member_expression(expression.as_member_expression()?, frame)?
            }
            _ => None,
        }
    }

    fn settle(&mut self, argument: &'a Expression<'a>) {
        self.settled_call = match unwrapped(argument) {
            Expression::CallExpression(call) => Some(call.span.start),
            _ => None,
        };
    }

    /// One link of a possibly optional chain.
    fn link(&mut self, expression: &'a Expression<'a>, frame: usize) -> Option<Option<Value<'a>>> {
        match expression {
            Expression::CallExpression(call) => self.call_expression(call, frame),
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => {
                self.member_expression(expression.as_member_expression()?, frame)
            }
            Expression::TSNonNullExpression(inner) => self.link(&inner.expression, frame),
            other => self.value(other, frame).map(Some),
        }
    }

    fn member_expression(
        &mut self,
        member: &'a MemberExpression<'a>,
        frame: usize,
    ) -> Option<Option<Value<'a>>> {
        if let Some(module) = self.whole_module(member.object(), frame) {
            let name = member.static_property_name()?;
            return self.exported(module, name, 0).map(Some);
        }
        let Some(object) = self.link(member.object(), frame)? else {
            return Some(None);
        };
        if member.optional() && object.nullish() {
            return Some(None);
        }
        let name = self.member_name(member, frame)?;
        if let Some(read) = self.read_getter(&object, &name)? {
            return Some(Some(read));
        }
        // An object without the private field throws.
        if matches!(member, MemberExpression::PrivateFieldExpression(_))
            && let Some(Value::Undefined) = self.member(&object, &name)
            && !matches!(&object, Value::Instance(holder) if holder.own(&name).is_some())
        {
            return None;
        }
        self.member(&object, &name).map(Some)
    }

    /// The module `object` stands for as a whole (`import * as sizes`).
    fn whole_module(&self, object: &Expression<'a>, frame: usize) -> Option<usize> {
        let Expression::Identifier(name) = object else {
            return None;
        };
        let (at, slot) = self.find(name.name.as_str(), frame)?;
        match self.frames.get(at)?.names.get(slot)?.1 {
            Binding::Module(module) => Some(module),
            _ => None,
        }
    }

    fn member_name(&mut self, member: &'a MemberExpression<'a>, frame: usize) -> Option<String> {
        match member {
            MemberExpression::StaticMemberExpression(member) => {
                Some(member.property.name.to_string())
            }
            MemberExpression::ComputedMemberExpression(member) => {
                let name = self.value(&member.expression, frame)?;
                name.to_key()
            }
            MemberExpression::PrivateFieldExpression(member) => {
                Some(format!("#{}", member.field.name))
            }
        }
    }

    /// An own property, or `None` for one a prototype may answer.
    fn member(&self, object: &Value<'a>, name: &str) -> Option<Value<'a>> {
        // The iterator every array, text or collection brings along: a
        // function nothing here calls.
        if builtins::is_iterator_key(name) {
            match object {
                Value::Arr(_) | Value::Str(_) | Value::Keyed(_) | Value::Args(_) => {
                    return Some(Value::Builtin("an iterator"));
                }
                Value::Host("Generator") => return Some(Value::Builtin("an iterator")),
                Value::Bool(_) | Value::Num(_) | Value::Date(_) => return Some(Value::Undefined),
                Value::Regex(_) | Value::Func(_) | Value::Promise(_) => {
                    return Some(Value::Undefined);
                }
                Value::Host(own) if prototype_of(own).is_some() => return Some(Value::Undefined),
                _ => {}
            }
        }
        if name == "constructor"
            && !matches!(object, Value::Obj(_) | Value::Builtin(_))
            && let Some(class) = builtins::own_class(object)
        {
            return Some(Value::Builtin(class));
        }
        let position = || array_place(name);
        match object {
            Value::Obj(members) => {
                budget::spend_names(members.len())?;
                if let Some((_, value)) = members.iter().find(|(known, _)| known == name) {
                    return Some(value.clone());
                }
                match name {
                    _ if builtins::is_bare(members) => Some(Value::Undefined),
                    "constructor" => builtin("Object").map(Value::Builtin),
                    _ => (!is_inherited(name)).then_some(Value::Undefined),
                }
            }
            Value::Arr(items) => match position() {
                Some(at) => Some(items.get(at).cloned().unwrap_or(Value::Undefined).filled()),
                None => match name {
                    "length" => Some(Value::Num(items.len() as f64)),
                    "constructor" => builtin("Array").map(Value::Builtin),
                    _ => None,
                },
            },
            Value::Args(items) => match position() {
                Some(at) => Some(items.get(at).cloned().unwrap_or(Value::Undefined)),
                None => (name == "length").then_some(Value::Num(items.len() as f64)),
            },
            Value::Keyed(collection) => collection.member(name),
            Value::Instance(instance) => {
                budget::spend_names(instance.members.borrow().len())?;
                if let Some(value) = instance.own(name) {
                    return Some(value);
                }
                (!is_inherited(name) && !classes::declares(instance.class, name))
                    .then_some(Value::Undefined)
            }
            Value::Str(letters) => match position() {
                Some(at) => letters.get(at..at + 1).map_or(Some(Value::Undefined), text),
                None => builtins::string_member(letters, name),
            },
            Value::Builtin(path) => builtins::builtin_member(path, name),
            Value::Bool(_) | Value::Num(_) if !is_inherited(name) && !name.starts_with("to") => {
                Some(Value::Undefined)
            }
            _ => None,
        }
    }

    fn call_expression(
        &mut self,
        call: &'a CallExpression<'a>,
        frame: usize,
    ) -> Option<Option<Value<'a>>> {
        let settles = self.settled_call.take() == Some(call.span.start);
        let callee = unwrapped(&call.callee);
        let Some(member) = callee.as_member_expression() else {
            let Some(callee) = self.link(callee, frame)? else {
                return Some(None);
            };
            if call.optional && callee.nullish() {
                return Some(None);
            }
            let args = self.arguments(&call.arguments, frame)?;
            self.settles = settles;
            return self.call(&callee, args).map(Some);
        };
        let private;
        let name = match member {
            MemberExpression::StaticMemberExpression(member) => member.property.name.as_str(),
            MemberExpression::PrivateFieldExpression(member) => {
                private = format!("#{}", member.field.name);
                private.as_str()
            }
            MemberExpression::ComputedMemberExpression(_) => return None,
        };
        if let Some(module) = self.whole_module(member.object(), frame) {
            let callee = self.exported(module, name, 0)?;
            let args = self.arguments(&call.arguments, frame)?;
            self.settles = settles;
            return self.call(&callee, args).map(Some);
        }
        if matches!(name, "push" | "unshift")
            && !call.optional
            && let Expression::Identifier(array) = member.object()
            && !self.is_an_instance(array.name.as_str(), frame)
        {
            let args = self.arguments(&call.arguments, frame)?;
            return self.grow(array.name.as_str(), name, args, frame).map(Some);
        }
        if !call.optional
            && !member.optional()
            && order::changes_an_array(name)
            && let Some((holder, field)) = self.changing_field(member.object(), frame)?
            && matches!(holder.own(&field), Some(Value::Arr(_)))
        {
            let args = self.arguments(&call.arguments, frame)?;
            return order::change_array(&holder, &field, name, args).map(Some);
        }
        let before = self.frames.len();
        let Some(object) = self.link(member.object(), frame)? else {
            return Some(None);
        };
        if member.optional() && object.nullish() {
            return Some(None);
        }
        // `Object.assign` writes to its first argument, so that must be a new
        // object.
        if name == "assign"
            && !matches!(call.arguments.first(), Some(Argument::ObjectExpression(_)))
        {
            return None;
        }
        let args = self.arguments(&call.arguments, frame)?;
        match &object {
            Value::Bool(_) | Value::Num(_) if name == "valueOf" && args.is_empty() => {
                Some(object.clone())
            }
            Value::Obj(members)
                if name == "hasOwnProperty" && args.len() == 1 && !builtins::is_bare(members) => {
                let name = args.first()?.to_key()?;
                Some(Value::Bool(members.iter().any(|(known, _)| *known == name)))
            }
            Value::Str(value) => builtins::string_method(self, value, name, &args),
            Value::Num(number) => builtins::number_method(*number, name, &args),
            Value::Regex(pattern) => match (name, args.as_slice()) {
                // A global search remembers where it stopped.
                ("test", [Value::Str(value)]) if !pattern.global => {
                    Some(Value::Bool(pattern.find(value, 0)?.is_some()))
                }
                _ => None,
            },
            Value::Arr(items) => match name {
                // These write to their receiver, so it must be a new array.
                "fill" | "splice" if !makes_new_array(member.object()) => None,
                "sort" | "reverse"
                    if !makes_new_array(member.object()) && self.is_held(items, before)? =>
                {
                    None
                }
                "sort" => builtins::sorted(self, items, &args),
                "reverse" => Value::array(items.iter().rev().cloned().collect()),
                _ => builtins::array_method(self, items, name, &args),
            },
            Value::Obj(_) | Value::Builtin(_) => {
                if name == "toString"
                    && matches!(&object, Value::Obj(members)
                        if members.iter().all(|(known, _)| known != name && !known.starts_with("__")))
                {
                    return text("[object Object]").map(Some);
                }
                let method = self.member(&object, name)?;
                if call.optional && method.nullish() {
                    return Some(None);
                }
                self.settles = settles;
                self.call(&method, args)
            }
            Value::Instance(_) | Value::Class(..) => self.call_method(&object, name, args),
            Value::Date(time) => builtins::date_method(Some(*time), name, &args),
            Value::Host("Date") => builtins::date_method(None, name, &args),
            Value::Keyed(collection) => collections::method(self, collection, name, &args),
            // `map.keys().next()`: no other name can ask for the second one.
            Value::Iterated(passing) if name == "next" && Rc::strong_count(passing) == 1 => {
                let first = passing.current()?.into_iter().next();
                let done = Value::Bool(first.is_none());
                let value = first.unwrap_or(Value::Undefined);
                Value::object(vec![("value".into(), value), ("done".into(), done)])
            }
            // `this` is not read, so the first argument is only passed over.
            Value::Func(_) if name == "call" => {
                self.call(&object, args.into_iter().skip(1).collect())
            }
            Value::Func(_) if name == "apply" => {
                let given = match args.get(1) {
                    None | Some(Value::Undefined | Value::Null) => Vec::new(),
                    Some(Value::Arr(items) | Value::Args(items)) => items.to_vec(),
                    Some(_) => return None,
                };
                self.call(&object, given)
            }
            Value::Bool(_) if name == "toString" && args.is_empty() => text(object.to_text()?),
            _ => None,
        }
        .map(Some)
    }

    fn arguments(&mut self, given: &'a [Argument<'a>], frame: usize) -> Option<Vec<Value<'a>>> {
        let mut args = Vec::new();
        for argument in given {
            match argument {
                Argument::SpreadElement(spread) => {
                    args.extend(self.spread(&spread.argument, frame)?)
                }
                argument => args.push(self.value(argument.as_expression()?, frame)?),
            }
        }
        Some(args)
    }

    fn spread(&mut self, argument: &'a Expression<'a>, frame: usize) -> Option<Vec<Value<'a>>> {
        self.value(argument, frame)?.iterated()
    }

    fn object(&mut self, object: &'a ObjectExpression<'a>, frame: usize) -> Option<Value<'a>> {
        let mut members: Vec<(String, Value<'a>)> = Vec::new();
        let set =
            |members: &mut Vec<(String, Value<'a>)>, name: String, value: Value<'a>| match members
                .iter_mut()
                .find(|(known, _)| *known == name)
            {
                Some(slot) => slot.1 = value,
                None => members.push((name, value)),
            };
        for property in &object.properties {
            match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    if property.kind != PropertyKind::Init {
                        return None;
                    }
                    let name = self.key(&property.key, property.computed, frame)?;
                    if name == "__proto__" {
                        return None;
                    }
                    let value = self.value(&property.value, frame)?;
                    budget::spend_names(members.len())?;
                    set(&mut members, name, value);
                }
                ObjectPropertyKind::SpreadProperty(spread) => {
                    match self.value(&spread.argument, frame)? {
                        Value::Obj(more) => {
                            for (name, value) in more.iter().filter(|(name, _)| name != BARE) {
                                budget::spend_names(members.len())?;
                                set(&mut members, name.clone(), value.clone());
                            }
                        }
                        Value::Undefined | Value::Null | Value::Bool(_) | Value::Num(_) => {}
                        _ => return None,
                    }
                }
            }
        }
        Value::object(members)
    }

    fn key(&mut self, key: &'a PropertyKey<'a>, computed: bool, frame: usize) -> Option<String> {
        match key {
            PropertyKey::StaticIdentifier(name) => Some(name.name.to_string()),
            PropertyKey::PrivateIdentifier(name) => Some(format!("#{}", name.name)),
            key => {
                let expression = key.as_expression()?;
                if !computed
                    && !matches!(
                        expression,
                        Expression::StringLiteral(_) | Expression::NumericLiteral(_)
                    )
                {
                    return None;
                }
                self.value(expression, frame)?.to_key()
            }
        }
    }

    fn unary(&mut self, unary: &'a UnaryExpression<'a>, frame: usize) -> Option<Value<'a>> {
        let operand = self.value(&unary.argument, frame)?;
        Some(match unary.operator {
            UnaryOperator::LogicalNot => Value::Bool(!operand.truthy()),
            UnaryOperator::UnaryNegation => match operand {
                Value::Big(number) => Value::Big(number.checked_neg()?),
                operand => Value::Num(-operand.to_number()?),
            },
            UnaryOperator::UnaryPlus if matches!(operand, Value::Big(_)) => return None,
            UnaryOperator::UnaryPlus => Value::Num(operand.to_number()?),
            UnaryOperator::Typeof => text(operand.kind())?,
            UnaryOperator::Void => Value::Undefined,
            UnaryOperator::BitwiseNot => match operand {
                Value::Big(_) => return None,
                operand => Value::Num(f64::from(!whole_32(operand.to_number()?))),
            },
            UnaryOperator::Delete => return None,
        })
    }

    fn assign(
        &mut self,
        assignment: &'a AssignmentExpression<'a>,
        frame: usize,
    ) -> Option<Value<'a>> {
        match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(name) => {
                let name = name.name.as_str();
                let value = if assignment.operator == AssignmentOperator::Assign {
                    self.value(&assignment.right, frame)?
                } else {
                    let before = self.read(name, frame)?;
                    if let Some(operator) = assignment.operator.to_logical_operator() {
                        if keeps_left(operator, &before) {
                            return Some(before);
                        }
                        self.value(&assignment.right, frame)?
                    } else {
                        let operator = assignment.operator.to_binary_operator()?;
                        let right = self.value(&assignment.right, frame)?;
                        binary_value(operator, &before, &right)?
                    }
                };
                self.write(name, value.clone(), frame)?;
                Some(value)
            }
            target => {
                // `out[key] = value` on an object only this call holds.
                let member = target.as_member_expression()?;
                let holder = self.written_place(member, frame)?;
                let name = self.member_name(member, frame)?;
                let value = if assignment.operator == AssignmentOperator::Assign {
                    self.value(&assignment.right, frame)?
                } else {
                    let operator = assignment.operator.to_binary_operator()?;
                    let before = self.held_at(&holder, &name, frame)?;
                    let right = self.value(&assignment.right, frame)?;
                    binary_value(operator, &before, &right)?
                };
                value.fits(1)?;
                self.write_at(&holder, name, value.clone(), frame)?;
                Some(value)
            }
        }
    }

    /// Whether the first `frames` scopes hold the array `items`. An array that
    /// an expression made and none of the scopes around it holds is gone after
    /// it, so nothing sees that `f(x).sort()` writes to it.
    fn is_held(&self, items: &Rc<Vec<Value<'a>>>, frames: usize) -> Option<bool> {
        for scope in self.frames.iter().take(frames) {
            budget::spend(1)?;
            for (_, name) in &scope.names {
                if let Binding::Value(value) = name
                    && value.reaches(items)?
                {
                    return Some(true);
                }
            }
        }
        for value in &self.frozen {
            if value.reaches(items)? {
                return Some(true);
            }
        }
        Some(false)
    }

    pub(super) fn freeze(&mut self, value: &Value<'a>) {
        if value.has_identity() {
            self.frozen.push(value.clone());
        }
    }

    /// The value a local of a running call holds, for a write to it.
    fn held(&mut self, name: &str, frame: usize) -> Option<&mut Value<'a>> {
        let (at, slot) = self.find(name, frame)?;
        let scope = self.frames.get_mut(at)?;
        if scope.lasting && !(self.order.running && scope.resets.contains(&name)) {
            return None;
        }
        match &mut scope.names.get_mut(slot)?.1 {
            Binding::Value(value) => Some(value),
            _ => None,
        }
    }

    fn write(&mut self, name: &str, value: Value<'a>, frame: usize) -> Option<()> {
        if self.order.running
            && let Some((at, slot)) = self.find(name, frame)
            && let Some(scope) = self.frames.get_mut(at)
            && scope.resets.contains(&name)
        {
            scope.names.get_mut(slot)?.1 = Binding::Value(value);
            return Some(());
        }
        *self.held(name, frame)? = value;
        Some(())
    }

    /// `out[name] = value` on an object or an array nothing else holds.
    fn write_member(
        &mut self,
        object: &str,
        name: String,
        value: Value<'a>,
        frame: usize,
    ) -> Option<()> {
        if let Some(holder) = self.changing(object, frame) {
            return order::change(&holder, name, value);
        }
        match self.held(object, frame)? {
            Value::Obj(members) if !name.starts_with("__") => {
                let members = Rc::get_mut(members)?;
                budget::spend_names(members.len())?;
                match members.iter_mut().find(|(known, _)| *known == name) {
                    Some(slot) => slot.1 = value,
                    None => members.push((name, value)),
                }
            }
            Value::Instance(instance) if !name.starts_with("__") => {
                let members = Rc::get_mut(instance)?.members.get_mut();
                budget::spend_names(members.len())?;
                match members.iter_mut().find(|(known, _)| *known == name) {
                    Some(slot) => slot.1 = value,
                    None => members.push((name, value)),
                }
            }
            Value::Arr(items) => {
                let at = array_place(&name)?;
                let items = Rc::get_mut(items)?;
                if at == items.len() {
                    items.push(value);
                } else {
                    *items.get_mut(at)? = value;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// `out.push(value)` on an array nothing else holds.
    fn grow(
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
        let items = Rc::get_mut(items)?;
        if method == "push" {
            items.extend(args);
        } else {
            budget::spend(items.len() / 16)?;
            items.splice(0..0, args);
        }
        Some(Value::Num(items.len() as f64))
    }
}

/// The name whose object an assignment to `member` changes.
fn written_object<'a>(member: &'a MemberExpression<'a>) -> Option<&'a str> {
    match member.object() {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::ThisExpression(_) => Some("this"),
        _ => None,
    }
}

/// The place in an array that a member name is, `None` for another name.
fn array_place(name: &str) -> Option<usize> {
    let at = name.parse::<usize>().ok()?;
    (at.to_string() == name).then_some(at)
}

/// Whether every object answers `name` through its prototype.
fn is_inherited(name: &str) -> bool {
    matches!(
        name,
        "constructor"
            | "toString"
            | "toLocaleString"
            | "valueOf"
            | "hasOwnProperty"
            | "isPrototypeOf"
            | "propertyIsEnumerable"
    ) || name.starts_with("__")
}

fn keeps_left(operator: LogicalOperator, left: &Value<'_>) -> bool {
    match operator {
        LogicalOperator::And => !left.truthy(),
        LogicalOperator::Or => left.truthy(),
        LogicalOperator::Coalesce => !left.nullish(),
    }
}

/// `expression` without the wrappers that only affect types.
pub(super) fn unwrapped<'a>(expression: &'a Expression<'a>) -> &'a Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => unwrapped(&inner.expression),
        Expression::TSNonNullExpression(inner) => unwrapped(&inner.expression),
        Expression::TSAsExpression(inner) => unwrapped(&inner.expression),
        other => other,
    }
}

/// Whether evaluating `expression` itself makes the array it gives.
fn makes_new_array(expression: &Expression<'_>) -> bool {
    match unwrapped(expression) {
        Expression::ArrayExpression(_) => true,
        // Each side is new, or not an array.
        Expression::LogicalExpression(either) => {
            makes_new_array(&either.left) && makes_new_array(&either.right)
        }
        Expression::NewExpression(new) => {
            matches!(&new.callee, Expression::Identifier(class) if class.name == "Array")
        }
        Expression::CallExpression(call) if matches!(&call.callee, Expression::Identifier(class) if class.name == "Array") => {
            true
        }
        Expression::CallExpression(call) => call
            .callee
            .as_member_expression()
            .and_then(MemberExpression::static_property_name)
            .is_some_and(|name| {
                matches!(
                    name,
                    "slice"
                        | "map"
                        | "filter"
                        | "concat"
                        | "split"
                        | "keys"
                        | "values"
                        | "from"
                        | "match"
                )
            }),
        _ => false,
    }
}

fn binary_value<'a>(
    operator: BinaryOperator,
    left: &Value<'a>,
    right: &Value<'a>,
) -> Option<Value<'a>> {
    use BinaryOperator as Op;
    if let (Value::Big(a), Value::Big(b)) = (left, right) {
        return Some(match operator {
            Op::Addition => Value::Big(a.checked_add(*b)?),
            Op::Subtraction => Value::Big(a.checked_sub(*b)?),
            Op::Multiplication => Value::Big(a.checked_mul(*b)?),
            Op::Division => Value::Big(a.checked_div(*b)?),
            Op::Remainder => Value::Big(a.checked_rem(*b)?),
            Op::LessThan => Value::Bool(a < b),
            Op::LessEqualThan => Value::Bool(a <= b),
            Op::GreaterThan => Value::Bool(a > b),
            Op::GreaterEqualThan => Value::Bool(a >= b),
            Op::Equality | Op::StrictEquality => Value::Bool(a == b),
            Op::Inequality | Op::StrictInequality => Value::Bool(a != b),
            _ => return None,
        });
    }
    // Arithmetic on a BigInt and a number throws; comparing them does not.
    let mixes = matches!((left, right), (Value::Big(_), _) | (_, Value::Big(_)));
    let calculates = matches!(
        operator,
        Op::Subtraction | Op::Multiplication | Op::Division | Op::Remainder | Op::Exponential
    );
    if mixes && calculates {
        return None;
    }
    let numbers = || Some((left.to_number()?, right.to_number()?));
    let order = |by_text: fn(&str, &str) -> bool, by_number: fn(&f64, &f64) -> bool| {
        Some(Value::Bool(match (left, right) {
            (Value::Str(a), Value::Str(b)) => {
                budget::spend_letters(a.len().min(b.len()))?;
                by_text(a, b)
            }
            _ => {
                let (a, b) = numbers()?;
                by_number(&a, &b)
            }
        }))
    };
    Some(match operator {
        Op::Addition => match (left, right) {
            (Value::Str(_) | Value::Arr(_) | Value::Obj(_), _)
            | (_, Value::Str(_) | Value::Arr(_) | Value::Obj(_)) => {
                return text(left.to_text()? + &right.to_text()?);
            }
            _ if mixes => return None,
            _ => {
                let (a, b) = numbers()?;
                Value::Num(a + b)
            }
        },
        Op::Subtraction => numbers().map(|(a, b)| Value::Num(a - b))?,
        Op::Multiplication => numbers().map(|(a, b)| Value::Num(a * b))?,
        Op::Division => numbers().map(|(a, b)| Value::Num(a / b))?,
        Op::Remainder => numbers().map(|(a, b)| Value::Num(a % b))?,
        // Only whole powers, which both languages compute exactly.
        Op::Exponential => {
            let (a, b) = numbers()?;
            Value::Num(builtins::power(a, b)?)
        }
        Op::StrictEquality => Value::Bool(left.strictly_equals(right)?),
        Op::StrictInequality => Value::Bool(!left.strictly_equals(right)?),
        Op::Equality | Op::Inequality => {
            let equal = if left.nullish() || right.nullish() {
                left.nullish() && right.nullish()
            } else if left.kind() == right.kind() {
                left.strictly_equals(right)?
            } else {
                return None;
            };
            Value::Bool(equal == (operator == Op::Equality))
        }
        Op::LessThan => order(|a, b| a < b, |a, b| a < b)?,
        Op::LessEqualThan => order(|a, b| a <= b, |a, b| a <= b)?,
        Op::GreaterThan => order(|a, b| a > b, |a, b| a > b)?,
        Op::GreaterEqualThan => order(|a, b| a >= b, |a, b| a >= b)?,
        Op::Instanceof => Value::Bool(builtins::instance_of(left, right)?),
        Op::In => match (left, right) {
            (Value::Str(name), Value::Obj(members)) => {
                if members.iter().any(|(known, _)| **known == **name) {
                    Value::Bool(true)
                } else if builtins::is_bare(members) {
                    Value::Bool(false)
                } else if is_inherited(name) {
                    return None;
                } else {
                    Value::Bool(false)
                }
            }
            _ => return None,
        },
        Op::BitwiseOR
        | Op::BitwiseXOR
        | Op::BitwiseAnd
        | Op::ShiftLeft
        | Op::ShiftRight
        | Op::ShiftRightZeroFill => {
            if matches!((left, right), (Value::Big(_), _) | (_, Value::Big(_))) {
                return None;
            }
            let (a, b) = numbers()?;
            Value::Num(of_bits(operator, whole_32(a), whole_32(b))?)
        }
    })
}

/// The number as the 32 bits a bit operator works on: the fraction goes, and
/// what is too large wraps around.
fn whole_32(number: f64) -> i32 {
    if number.is_finite() {
        (number.trunc() % 4_294_967_296.0) as i64 as i32
    } else {
        0
    }
}

fn of_bits(operator: BinaryOperator, a: i32, b: i32) -> Option<f64> {
    use BinaryOperator as Op;
    // Only the last five bits of the distance count.
    let by = b & 31;
    Some(match operator {
        Op::BitwiseOR => f64::from(a | b),
        Op::BitwiseXOR => f64::from(a ^ b),
        Op::BitwiseAnd => f64::from(a & b),
        Op::ShiftLeft => f64::from((i64::from(a) << by) as i32),
        Op::ShiftRight => f64::from(a >> by),
        Op::ShiftRightZeroFill => ((i64::from(a) & 0xffff_ffff) >> by) as f64,
        _ => return None,
    })
}

/// The names a statement list declares, each unread until it runs, except
/// functions, which are ready from the start.
pub(super) fn declared_names<'a>(statements: &'a [Statement<'a>]) -> Vec<(&'a str, Binding<'a>)> {
    let mut names = Vec::new();
    for statement in statements {
        match statement {
            Statement::ExportNamedDeclaration(export) => {
                if let Some(declaration) = &export.declaration {
                    declaration_names(declaration, &mut names);
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::FunctionDeclaration(function) =
                    &export.declaration
                {
                    function_name(function, &mut names);
                }
                if let ExportDefaultDeclarationKind::ClassDeclaration(class) = &export.declaration
                    && let Some(name) = &class.id
                {
                    names.push((name.name.as_str(), class_binding(class)));
                }
            }
            Statement::ImportDeclaration(import) => {
                for specifier in import.specifiers.iter().flatten() {
                    names.push((specifier.local().name.as_str(), Binding::Unread));
                }
            }
            statement => {
                if let Some(declaration) = statement.as_declaration() {
                    declaration_names(declaration, &mut names);
                }
            }
        }
    }
    names
}

fn function_name<'a>(function: &'a Function<'a>, names: &mut Vec<(&'a str, Binding<'a>)>) {
    // An overload signature has no body.
    if let (Some(name), Some(_)) = (&function.id, &function.body) {
        names.push((name.name.as_str(), Binding::Function(function)));
    }
}

fn class_binding<'a>(class: &'a Class<'a>) -> Binding<'a> {
    if classes::is_readable(class) {
        Binding::Class(class)
    } else {
        Binding::Unread
    }
}

pub(super) fn declaration_names<'a>(
    declaration: &'a Declaration<'a>,
    names: &mut Vec<(&'a str, Binding<'a>)>,
) {
    match declaration {
        Declaration::FunctionDeclaration(function) => function_name(function, names),
        Declaration::VariableDeclaration(variables) => {
            for declarator in &variables.declarations {
                let whole = matches!(declarator.id, BindingPattern::BindingIdentifier(_));
                let follows = !variables.kind.is_var();
                for name in declarator.id.get_binding_identifiers() {
                    let binding = match &declarator.init {
                        Some(init) if whole && follows => Binding::Pending(init),
                        Some(init) if follows => Binding::Part(&declarator.id, init),
                        _ => Binding::Unread,
                    };
                    names.push((name.name.as_str(), binding));
                }
            }
        }
        Declaration::ClassDeclaration(class) => {
            if let Some(name) = &class.id {
                names.push((name.name.as_str(), class_binding(class)));
            }
        }
        Declaration::TSEnumDeclaration(declared) => {
            names.push((declared.id.name.as_str(), Binding::Unread));
        }
        _ => {}
    }
}
