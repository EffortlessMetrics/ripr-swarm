//! Runs one version of the owner, and the expression an assertion observes,
//! over literal values.
//!
//! The reader has no notion of a failure it can describe: whatever it does
//! not model (an import, a class that extends another, a write to module
//! state, a prototype method) is `None`, and the caller keeps its verdict. A `throw` ends the
//! reading the same way, and leaves what it threw in `thrown`.

use super::budget;
use super::builtins;
use super::classes::{self, ClassOf};
use super::pattern::Pattern;
use super::values::{Func, TEXT_LIMIT, Value, builtin, text, whole};
use oxc_ast::ast::*;
use std::collections::BTreeSet;
use std::rc::Rc;

/// Expressions inside one another, a recursive call included.
const NESTING: usize = 200;

#[derive(Clone)]
pub(super) enum Binding<'a> {
    Value(Value<'a>),
    /// A `const` whose initializer has not been needed yet.
    Pending(&'a Expression<'a>),
    /// A name of `const { a } = value` or `const [a] = value`, likewise.
    Part(&'a Expression<'a>, Place<'a>),
    /// A function declaration.
    Function(&'a Function<'a>),
    Class(&'a Class<'a>),
    /// A `let` of the test file that a hook assigns; `None` until it has.
    Slot(Option<Value<'a>>),
    /// A name the reader does not follow: an import, a parameter of the test
    /// callback, a `let` something assigns.
    Unread,
}

/// Where a destructured name takes its value from.
#[derive(Clone, Copy)]
pub(super) enum Place<'a> {
    Member(&'a str),
    Item(usize),
}

struct Frame<'a> {
    names: Vec<(&'a str, Binding<'a>)>,
    parent: Option<usize>,
    /// Module or test-scope state, or a finished call's: never written.
    lasting: bool,
}

/// How a statement ended.
enum Flow<'a> {
    Next,
    Return(Value<'a>),
    Break,
    Continue,
}

/// A function that was called, and its arguments.
pub(super) type Call<'a> = (Value<'a>, Vec<Value<'a>>);
/// What a `throw` statement threw, as far as it could be read.
pub(super) struct Thrown<'a> {
    /// `RangeError` in `throw new RangeError("low")`.
    pub(super) class: Option<&'a str>,
    /// Whether the class is a built-in one, which the module does not rebind.
    pub(super) builtin: bool,
    /// The message of a built-in error.
    pub(super) message: Option<String>,
}

/// The built-in classes whose first argument is the message.
pub(super) const ERRORS: [&str; 7] = [
    "Error",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
];

pub(super) struct Run<'a> {
    frames: Vec<Frame<'a>>,
    nesting: usize,
    /// The owner's body; the arguments of each call made from outside it are
    /// recorded.
    owner: Option<&'a FunctionBody<'a>>,
    in_owner: bool,
    /// Objects made with `new` in this reading.
    pub(super) made: usize,
    pub(super) owner_calls: Vec<Call<'a>>,
    /// The body of the function inside the owner that holds the changed text,
    /// and the calls of it (#22824).
    pub(super) held: Option<*const ()>,
    pub(super) held_calls: Vec<Call<'a>>,
    /// Whether a loop statement ran. The credit reading leaves loops out.
    pub(super) looped: bool,
    /// Set by a `throw` that nothing between it and the observed expression
    /// caught or turned into a promise.
    pub(super) thrown: Option<Thrown<'a>>,
    /// A literal of the test file and the value to read in its place.
    pub(super) moved: Option<(*const (), Value<'a>)>,
    /// Built-in globals the run read.
    pub(super) globals: BTreeSet<&'static str>,
    /// Module `const`s that hold an array or an object.
    pub(super) shared: BTreeSet<&'a str>,
    /// The same for a test file's; the two files may use one name twice.
    pub(super) shared_in_test: BTreeSet<&'a str>,
    /// The scopes around the assertion of a test file.
    pub(super) test_frames: std::ops::Range<usize>,
    /// One of them holds another array or object, which other code of the file
    /// can hand out and a test can then write.
    pub(super) shared_holds_more: bool,
    /// The ones that do, and whether a test file declares them.
    pub(super) nested: BTreeSet<(bool, &'a str)>,
    /// Where the call stands whose result is awaited or returned at once.
    settled_call: Option<u32>,
    /// The call about to run is that one.
    settles: bool,
    /// Whether an `await` ran since the innermost loose call began.
    awaited: bool,
    /// Those of them that came with a function: calling it may change them.
    pub(super) alive: BTreeSet<&'a str>,
}

impl<'a> Run<'a> {
    pub(super) fn new() -> Self {
        Self {
            frames: Vec::new(),
            nesting: 0,
            owner: None,
            in_owner: false,
            made: 0,
            looped: false,
            thrown: None,
            moved: None,
            owner_calls: Vec::new(),
            held: None,
            held_calls: Vec::new(),
            globals: BTreeSet::new(),
            shared: BTreeSet::new(),
            shared_in_test: BTreeSet::new(),
            test_frames: 0..0,
            shared_holds_more: false,
            alive: BTreeSet::new(),
            nested: BTreeSet::new(),
            settled_call: None,
            settles: false,
            awaited: false,
        }
    }

    fn unless_moved<T>(&self, literal: &T, value: Option<Value<'a>>) -> Option<Value<'a>> {
        match &self.moved {
            Some((at, moved)) if *at == std::ptr::from_ref(literal).cast() => Some(moved.clone()),
            _ => value,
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
        });
        self.frames.len() - 1
    }

    /// Reads the owner `name` of the module in `frame` and starts recording
    /// its calls.
    pub(super) fn follow_owner(&mut self, name: &'a str, frame: usize) -> Option<Value<'a>> {
        let owner = self.read(name, frame)?;
        match &owner {
            Value::Func(function) => self.owner = Some(function.body),
            Value::Obj(_) if self.held.is_some() => {}
            Value::Class(_) => {}
            _ => return None,
        }
        Some(owner)
    }

    /// The function [`Run::held`] in what the owner returned, or in the owner.
    pub(super) fn held_in(&self, value: &Value<'a>) -> Option<Value<'a>> {
        match value {
            Value::Func(function) => {
                std::ptr::addr_eq(self.held?, function.body).then(|| value.clone())
            }
            Value::Obj(members) => {
                budget::spend_names(members.len())?;
                members.iter().find_map(|(_, member)| self.held_in(member))
            }
            _ => None,
        }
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

    pub(super) fn read(&mut self, name: &'a str, frame: usize) -> Option<Value<'a>> {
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
        let lasting = scope.lasting;
        let mut came_with_function = false;
        let value = match scope.names.get(slot)?.1.clone() {
            Binding::Value(value) => value,
            Binding::Unread => return None,
            Binding::Slot(value) => return value,
            Binding::Class(class) => Value::Class(Rc::new(ClassOf { class, frame: at })),
            Binding::Function(function) => self.function(function, at)?,
            Binding::Pending(initializer) => {
                // An initializer that reads itself finds no value.
                self.frames.get_mut(at)?.names.get_mut(slot)?.1 = Binding::Unread;
                let first = self.frames.len();
                let value = self.value(initializer, at)?;
                if lasting {
                    // What it made is as old as the constant.
                    for frame in self.frames.iter_mut().skip(first) {
                        frame.lasting = true;
                    }
                }
                self.frames.get_mut(at)?.names.get_mut(slot)?.1 = Binding::Value(value.clone());
                value
            }
            // Read anew each time, so that what stood beside it is known.
            Binding::Part(initializer, place) => {
                self.frames.get_mut(at)?.names.get_mut(slot)?.1 = Binding::Unread;
                let from = self.value(initializer, at)?;
                self.frames.get_mut(at)?.names.get_mut(slot)?.1 = Binding::Part(initializer, place);
                came_with_function = from.holds_a_function();
                match (place, &from) {
                    (Place::Member(member), _) => self.member(&from, member)?,
                    (Place::Item(item), Value::Arr(items)) => {
                        items.get(item).cloned().unwrap_or(Value::Undefined)
                    }
                    (Place::Item(_), _) => return None,
                }
            }
        };
        if lasting && self.made > 0 && value.holds_an_instance() {
            // Any code before this may have changed it.
            return None;
        }
        if lasting && matches!(value, Value::Arr(_) | Value::Obj(_)) {
            let in_test = self.test_frames.contains(&at);
            if in_test {
                self.shared_in_test.insert(name);
            } else {
                self.shared.insert(name);
            }
            if value.holds_a_reference() {
                self.shared_holds_more = true;
                self.nested.insert((in_test, name));
            }
            if came_with_function || value.holds_a_function() {
                self.alive.insert(name);
            }
        }
        Some(value)
    }

    pub(super) fn function(&self, function: &'a Function<'a>, frame: usize) -> Option<Value<'a>> {
        if function.generator {
            return Some(Value::Closed);
        }
        Some(Value::Func(Rc::new(Func {
            params: &function.params,
            body: function.body.as_ref()?,
            expression: false,
            is_async: function.r#async,
            frame,
            arrow: false,
            this: None,
        })))
    }

    pub(super) fn call(&mut self, callee: &Value<'a>, args: Vec<Value<'a>>) -> Option<Value<'a>> {
        budget::spend(1)?;
        let function = match callee {
            Value::Func(function) => function.clone(),
            Value::Builtin(path) => return builtins::call_builtin(path, &args),
            _ => return None,
        };
        let is_owner = self
            .owner
            .is_some_and(|owner| std::ptr::eq(owner, function.body));
        if is_owner && !self.in_owner {
            self.owner_calls.push((callee.clone(), args.clone()));
        }
        // One called while it runs is part of the call around it, but the
        // owner runs only to hand it out.
        if self
            .held
            .is_some_and(|held| std::ptr::addr_eq(held, function.body))
        {
            self.held_calls.push((callee.clone(), args.clone()));
        }
        let outer = self.in_owner;
        self.in_owner |= is_owner;
        let settled = std::mem::take(&mut self.settles);
        let awaited = std::mem::take(&mut self.awaited);
        let first = self.frames.len();
        let result = self.body(&function, args);
        // What the call leaves to a closure outlives it: a later call that
        // writes there (`get: () => i++`) depends on the calls before it.
        budget::spend((self.frames.len() - first) / 16)?;
        for frame in self.frames.iter_mut().skip(first) {
            frame.lasting = true;
        }
        self.in_owner = outer;
        if function.is_async {
            // It rejects its promise instead.
            self.thrown = None;
        }
        // `later(); if (size < 10)`: what follows an `await` in there runs
        // after the caller's next lines, not before them.
        if function.is_async && self.awaited && outer && !settled {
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
        let this = match &function.this {
            _ if function.arrow => Vec::new(),
            Some(object) => vec![("this", Binding::Value(Value::Instance(object.clone())))],
            None => vec![("this", Binding::Unread)],
        };
        let frame = self.frame(Some(function.frame), false, this);
        let mut args = args.into_iter();
        for parameter in &function.params.items {
            let given = args.next().unwrap_or(Value::Undefined);
            let given = match (&given, &parameter.initializer) {
                (Value::Undefined, Some(initializer)) => self.value(initializer, frame)?,
                _ => given,
            };
            self.bind(&parameter.pattern, given, frame)?;
        }
        if let Some(rest) = &function.params.rest {
            self.bind(&rest.rest.argument, Value::array(args.collect())?, frame)?;
        }
        self.parameter_fields(function, frame)?;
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
    fn bind(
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
                    let part = match &value {
                        Value::Instance(object) => self.field(object, &name)?,
                        value => self.member(value, &name)?,
                    };
                    taken.push(name);
                    self.bind(&property.value, part, frame)?;
                }
                if let Some(rest) = &object.rest {
                    let Value::Obj(members) = &value else {
                        return None;
                    };
                    let rest_of = members
                        .iter()
                        .filter(|(name, _)| !taken.contains(name))
                        .cloned()
                        .collect();
                    self.bind(&rest.argument, Value::object(rest_of)?, frame)?;
                }
            }
            BindingPattern::ArrayPattern(array) => {
                let Value::Arr(items) = &value else {
                    return None;
                };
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

    /// Runs statements of a test one after the other. `None` when one of them
    /// leaves the test.
    pub(super) fn run_in(&mut self, statement: &'a Statement<'a>, frame: usize) -> Option<()> {
        matches!(self.statement(statement, frame)?, Flow::Next).then_some(())
    }

    /// Declares what `statements` will, before the first of them runs.
    pub(super) fn open(&mut self, statements: &'a [Statement<'a>], frame: usize) -> Option<()> {
        // Names the block declares hide the outer ones from its first line.
        let declared = declared_names(statements);
        for (name, binding) in declared {
            let binding = match binding {
                Binding::Function(function) => Binding::Function(function),
                _ => Binding::Unread,
            };
            self.frames.get_mut(frame)?.names.push((name, binding));
        }
        Some(())
    }

    fn block(&mut self, statements: &'a [Statement<'a>], frame: usize) -> Option<Flow<'a>> {
        self.open(statements, frame)?;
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
                // JavaScript also visits what the body adds to the list. The
                // loop keeps hold of it, so such a write ends the reading:
                // `grow` changes only a list nothing else holds.
                let items: Rc<Vec<Value<'a>>> = match self.value(&each.right, frame)? {
                    Value::Arr(items) => {
                        budget::spend(items.len())?;
                        items
                    }
                    Value::Str(letters) => Rc::new(
                        letters
                            .chars()
                            .map(|letter| text(letter.to_string()))
                            .collect::<Option<_>>()?,
                    ),
                    _ => return None,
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
            Statement::ThrowStatement(throw) => {
                self.thrown = Some(self.thrown_by(&throw.argument, frame));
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

    /// The operand itself may fail or not be read; it throws either way.
    fn thrown_by(&mut self, operand: &'a Expression<'a>, frame: usize) -> Thrown<'a> {
        let unread = Thrown {
            class: None,
            builtin: false,
            message: None,
        };
        let Expression::NewExpression(made) = unwrapped(operand) else {
            return unread;
        };
        let Expression::Identifier(class) = &made.callee else {
            return unread;
        };
        let class = class.name.as_str();
        let builtin = ERRORS.contains(&class) && self.find(class, frame).is_none();
        let message = match self.arguments(&made.arguments, frame).as_deref() {
            Some([Value::Str(message), ..]) if builtin => Some(message.to_string()),
            _ => None,
        };
        Thrown {
            class: Some(class),
            builtin,
            message,
        }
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
        if self.thrown.take().is_some() {
            // Something went on after a `throw`: not a reading to rely on.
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
            Expression::NumericLiteral(literal) => {
                self.unless_moved(literal.as_ref(), Some(Value::Num(literal.value)))
            }
            Expression::StringLiteral(literal) => {
                self.unless_moved(literal.as_ref(), text(literal.value.as_str()))
            }
            Expression::BooleanLiteral(literal) => {
                self.unless_moved(literal.as_ref(), Some(Value::Bool(literal.value)))
            }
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
            Expression::ArrayExpression(array) => {
                let mut items = Vec::new();
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            items.extend(self.spread(&spread.argument, frame)?);
                        }
                        ArrayExpressionElement::Elision(_) => return None,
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
                frame,
                arrow: true,
                this: None,
            }))),
            // A named function expression can also call itself by that name.
            Expression::FunctionExpression(function) if function.id.is_none() => {
                self.function(function, frame)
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
                let (before, after) = match &update.argument {
                    SimpleAssignmentTarget::AssignmentTargetIdentifier(name) => {
                        let name = name.name.as_str();
                        let Value::Num(before) = self.read(name, frame)? else {
                            return None;
                        };
                        self.write(name, Value::Num(before + step), frame)?;
                        (before, before + step)
                    }
                    target => {
                        // `this.count++`
                        let member = target.as_member_expression()?;
                        if !classes::is_place(member.object()) {
                            return None;
                        }
                        let Value::Instance(object) = self.value(member.object(), frame)? else {
                            return None;
                        };
                        let name = self.member_name(member, frame)?;
                        let Value::Num(before) = self.field(&object, &name)? else {
                            return None;
                        };
                        self.set_field(&object, &name, Value::Num(before + step))?;
                        (before, before + step)
                    }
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
            Expression::ThisExpression(_) => self.read("this", frame),
            Expression::NewExpression(made) => self.make(made, frame),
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
            Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::PrivateFieldExpression(_) => {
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
        let Some(object) = self.link(member.object(), frame)? else {
            return Some(None);
        };
        if member.optional() && object.nullish() {
            return Some(None);
        }
        let name = self.member_name(member, frame)?;
        if let Value::Instance(object) = &object {
            return self.field(object, &name).map(Some);
        }
        self.member(&object, &name).map(Some)
    }

    pub(super) fn member_name(
        &mut self,
        member: &'a MemberExpression<'a>,
        frame: usize,
    ) -> Option<String> {
        match member {
            MemberExpression::StaticMemberExpression(member) => {
                Some(member.property.name.to_string())
            }
            MemberExpression::ComputedMemberExpression(member) => {
                let name = self.value(&member.expression, frame)?;
                match name {
                    Value::Str(_) | Value::Num(_) => name.to_text(),
                    _ => None,
                }
            }
            MemberExpression::PrivateFieldExpression(member) => {
                Some(classes::private_name(member.field.name.as_str()))
            }
        }
    }

    /// An own property, or `None` for one a prototype may answer.
    fn member(&self, object: &Value<'a>, name: &str) -> Option<Value<'a>> {
        let position = || {
            name.parse::<usize>()
                .ok()
                .filter(|at| at.to_string() == name)
        };
        match object {
            Value::Obj(members) => {
                budget::spend_names(members.len())?;
                if let Some((_, value)) = members.iter().find(|(known, _)| known == name) {
                    return Some(value.clone());
                }
                let inherited = matches!(
                    name,
                    "constructor"
                        | "toString"
                        | "toLocaleString"
                        | "valueOf"
                        | "hasOwnProperty"
                        | "isPrototypeOf"
                        | "propertyIsEnumerable"
                ) || name.starts_with("__");
                (!inherited).then_some(Value::Undefined)
            }
            Value::Arr(items) => match position() {
                Some(at) => Some(items.get(at).cloned().unwrap_or(Value::Undefined)),
                None => (name == "length").then_some(Value::Num(items.len() as f64)),
            },
            Value::Str(letters) => match position() {
                Some(at) => letters.get(at..at + 1).map_or(Some(Value::Undefined), text),
                None => builtins::string_member(letters, name),
            },
            Value::Builtin(path) => builtins::builtin_member(path, name),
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
        let name = match member {
            MemberExpression::StaticMemberExpression(member) => member.property.name.as_str(),
            MemberExpression::PrivateFieldExpression(private) => {
                let name = classes::private_name(private.field.name.as_str());
                let Value::Instance(object) = self.value(&private.object, frame)? else {
                    return None;
                };
                let args = self.arguments(&call.arguments, frame)?;
                return self.call_method(&object, &name, args).map(Some);
            }
            MemberExpression::ComputedMemberExpression(_) => return None,
        };
        if matches!(name, "push" | "unshift" | "pop" | "shift")
            && !call.optional
            && !member.optional()
            && classes::is_place(member.object())
            && matches!(self.value(member.object(), frame)?, Value::Arr(_))
        {
            let args = self.arguments(&call.arguments, frame)?;
            return self.resize(member.object(), name, args, frame).map(Some);
        }
        let Some(object) = self.link(member.object(), frame)? else {
            return Some(None);
        };
        if member.optional() && object.nullish() {
            return Some(None);
        }
        let args = self.arguments(&call.arguments, frame)?;
        match &object {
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
                "sort" if makes_new_array(member.object()) => builtins::sorted(self, items, &args),
                "reverse" if makes_new_array(member.object()) => {
                    Value::array(items.iter().rev().cloned().collect())
                }
                _ => builtins::array_method(self, items, name, &args),
            },
            Value::Instance(object) if !call.optional => self.call_method(object, name, args),
            Value::Class(of) if !call.optional => self.call_static(of, name, args),
            Value::Obj(_) | Value::Builtin(_) => {
                let method = self.member(&object, name)?;
                if call.optional && method.nullish() {
                    return Some(None);
                }
                self.settles = settles;
                self.call(&method, args)
            }
            _ => None,
        }
        .map(Some)
    }

    pub(super) fn arguments(
        &mut self,
        given: &'a [Argument<'a>],
        frame: usize,
    ) -> Option<Vec<Value<'a>>> {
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
        match self.value(argument, frame)? {
            Value::Arr(items) => {
                budget::spend(items.len())?;
                Some(items.to_vec())
            }
            Value::Str(letters) => letters
                .chars()
                .map(|letter| text(letter.to_string()))
                .collect(),
            _ => None,
        }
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
                            for (name, value) in more.iter() {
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
            PropertyKey::PrivateIdentifier(_) => None,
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
                match self.value(expression, frame)? {
                    name @ (Value::Str(_) | Value::Num(_)) => name.to_text(),
                    _ => None,
                }
            }
        }
    }

    fn unary(&mut self, unary: &'a UnaryExpression<'a>, frame: usize) -> Option<Value<'a>> {
        let operand = self.value(&unary.argument, frame)?;
        Some(match unary.operator {
            UnaryOperator::LogicalNot => Value::Bool(!operand.truthy()),
            UnaryOperator::UnaryNegation => Value::Num(-operand.to_number()?),
            UnaryOperator::UnaryPlus => Value::Num(operand.to_number()?),
            UnaryOperator::Typeof => text(operand.kind())?,
            UnaryOperator::Void => Value::Undefined,
            UnaryOperator::BitwiseNot | UnaryOperator::Delete => return None,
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
                // `out[key] = value` on an object only this call holds, or
                // `this.count = value`.
                let member = target.as_member_expression()?;
                if !classes::is_place(member.object()) {
                    return None;
                }
                if let Value::Instance(object) = self.value(member.object(), frame)? {
                    let name = self.member_name(member, frame)?;
                    let value = if assignment.operator == AssignmentOperator::Assign {
                        self.value(&assignment.right, frame)?
                    } else {
                        let before = self.field(&object, &name)?;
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
                    self.set_field(&object, &name, value.clone())?;
                    return Some(value);
                }
                let name = self.member_name(member, frame)?;
                let value = if assignment.operator == AssignmentOperator::Assign {
                    self.value(&assignment.right, frame)?
                } else {
                    let operator = assignment.operator.to_binary_operator()?;
                    let object = self.value(member.object(), frame)?;
                    let before = self.member(&object, &name)?;
                    drop(object);
                    let right = self.value(&assignment.right, frame)?;
                    binary_value(operator, &before, &right)?
                };
                value.fits(1)?;
                let written = value.clone();
                self.change(member.object(), frame, |object| {
                    let Value::Obj(members) = object else {
                        return None;
                    };
                    if name.starts_with("__") {
                        return None;
                    }
                    let members = Rc::get_mut(members)?;
                    budget::spend_names(members.len())?;
                    match members.iter_mut().find(|(known, _)| *known == name) {
                        Some(slot) => slot.1 = written,
                        None => members.push((name, written)),
                    }
                    Some(())
                })?;
                Some(value)
            }
        }
    }

    /// The value a local of a running call holds, for a write to it.
    pub(super) fn held(&mut self, name: &str, frame: usize) -> Option<&mut Value<'a>> {
        let (at, slot) = self.find(name, frame)?;
        let scope = self.frames.get_mut(at)?;
        let lasting = scope.lasting;
        match &mut scope.names.get_mut(slot)?.1 {
            Binding::Slot(value) => value.as_mut(),
            _ if lasting => None,
            Binding::Value(value) => Some(value),
            _ => None,
        }
    }

    fn write(&mut self, name: &str, value: Value<'a>, frame: usize) -> Option<()> {
        let (at, slot) = self.find(name, frame)?;
        if let Binding::Slot(slot) = &mut self.frames.get_mut(at)?.names.get_mut(slot)?.1 {
            *slot = Some(value);
            return Some(());
        }
        *self.held(name, frame)? = value;
        Some(())
    }

    /// `out.push(value)` on an array nothing else holds.
    fn resize(
        &mut self,
        array: &'a Expression<'a>,
        method: &str,
        args: Vec<Value<'a>>,
        frame: usize,
    ) -> Option<Value<'a>> {
        for value in &args {
            value.fits(1)?;
        }
        self.change(array, frame, |array| {
            let Value::Arr(items) = array else {
                return None;
            };
            let items = Rc::get_mut(items)?;
            match method {
                "push" => items.extend(args),
                "pop" => return Some(items.pop().unwrap_or(Value::Undefined)),
                "shift" => {
                    budget::spend(items.len() / 16)?;
                    return Some(if items.is_empty() {
                        Value::Undefined
                    } else {
                        items.remove(0)
                    });
                }
                _ => {
                    budget::spend(items.len() / 16)?;
                    items.splice(0..0, args);
                }
            }
            Some(Value::Num(items.len() as f64))
        })
    }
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
        Expression::CallExpression(call) => call
            .callee
            .as_member_expression()
            .and_then(MemberExpression::static_property_name)
            .is_some_and(|name| {
                matches!(
                    name,
                    "slice" | "map" | "filter" | "concat" | "split" | "keys" | "values"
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
            (Value::Str(_), _) | (_, Value::Str(_)) => {
                return text(left.to_text()? + &right.to_text()?);
            }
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
            if a.fract() != 0.0 || b.fract() != 0.0 || !(0.0..=53.0).contains(&b) {
                return None;
            }
            let mut power = 1.0;
            for _ in 0..whole(b) {
                power *= a;
            }
            if power.abs() > 9_007_199_254_740_991.0 {
                return None;
            }
            Value::Num(power)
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
        Op::In => match (left, right) {
            (Value::Str(name), Value::Obj(members)) => {
                if members.iter().any(|(known, _)| **known == **name) {
                    Value::Bool(true)
                } else if matches!(&**name, "constructor" | "toString" | "valueOf")
                    || name.contains("rop")
                    || name.starts_with("__")
                {
                    return None;
                } else {
                    Value::Bool(false)
                }
            }
            _ => return None,
        },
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

/// Where a pattern of one level puts `name`. A default, a rest and a nested
/// pattern are not followed.
fn place_of<'a>(pattern: &'a BindingPattern<'a>, name: &str) -> Option<Place<'a>> {
    let is_it = |pattern: &BindingPattern<'_>| matches!(pattern, BindingPattern::BindingIdentifier(known) if known.name == name);
    match pattern {
        BindingPattern::ObjectPattern(object) => object
            .properties
            .iter()
            .find(|property| !property.computed && is_it(&property.value))
            .and_then(|property| match &property.key {
                PropertyKey::StaticIdentifier(key) => Some(Place::Member(key.name.as_str())),
                PropertyKey::StringLiteral(key) => Some(Place::Member(key.value.as_str())),
                _ => None,
            }),
        BindingPattern::ArrayPattern(array) => array
            .elements
            .iter()
            .position(|element| element.as_ref().is_some_and(is_it))
            .map(Place::Item),
        _ => None,
    }
}

fn declaration_names<'a>(
    declaration: &'a Declaration<'a>,
    names: &mut Vec<(&'a str, Binding<'a>)>,
) {
    match declaration {
        Declaration::FunctionDeclaration(function) => function_name(function, names),
        Declaration::VariableDeclaration(variables) => {
            for declarator in &variables.declarations {
                let whole = matches!(declarator.id, BindingPattern::BindingIdentifier(_));
                for name in declarator.id.get_binding_identifiers() {
                    let binding = match &declarator.init {
                        Some(init) if whole && !variables.kind.is_var() => Binding::Pending(init),
                        Some(init) if !variables.kind.is_var() => {
                            match place_of(&declarator.id, name.name.as_str()) {
                                Some(place) => Binding::Part(init, place),
                                None => Binding::Unread,
                            }
                        }
                        _ => Binding::Unread,
                    };
                    names.push((name.name.as_str(), binding));
                }
            }
        }
        Declaration::ClassDeclaration(class) => {
            if let Some(name) = &class.id {
                names.push((name.name.as_str(), Binding::Class(class)));
            }
        }
        Declaration::TSEnumDeclaration(declared) => {
            names.push((declared.id.name.as_str(), Binding::Unread));
        }
        _ => {}
    }
}
