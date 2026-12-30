//! Runs a function on the calls its tests make, once per version (#21049).
//!
//! `text = value.strip()` and then `if len(text) <= 3:` compares nothing the
//! call spells, so no textual rule ties `assert label(" abc ") == "short"` to
//! it. This module is a small interpreter: it runs the owner's assignments,
//! `if` statements, loops and expressions over plain values, and [`witness`]
//! gives it a test's calls. [`methods`]
//! runs a plain method on the object a test builds for it.
//!
//! A `raise` that names its exception ends a run with an [`Answer`] of its own,
//! as a return does, and [`caught`] reads the `except` that takes one.
//! Everything outside the model is `None`: `with`,
//! another attribute, an import other than of `math`, a write to anything but a local, and any operation
//! whose result here could differ from Python's. A list or dict changes in
//! place only under a name that owns it (`growing.rs`), so two names for one
//! list are no concern. Text is ASCII, where Python's case and whitespace rules agree
//! with Rust's.

use super::module_constants::{ModuleBindingFacts, body_bound_names, walk_expr};
use rustpython_parser::ast::{self, Constant, Expr, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};

mod builtins;
mod caught;
mod equal_answers;
mod formats;
mod gathered;
mod growing;
mod methods;
mod raised;
mod tables;
mod telling_input;
mod texts;
mod witness;

pub(super) use equal_answers::{equal_answers, forwarded_answers_alike};
use raised::{Answer, Raised};
pub(super) use witness::WitnessSite;

/// Expressions and statements one version may run for one test.
const STEP_LIMIT: usize = 20_000;
/// Calls of the module's own functions inside one another.
const MAX_CALLS: usize = 8;
/// Expressions inside one another.
const MAX_NESTING: usize = 64;
/// The longest text or list a run builds.
const MAX_SIZE: usize = 4096;
/// Items copied out of locals by one run.
const MAX_COPIED: usize = 1_000_000;

#[derive(Clone, Debug)]
enum Value {
    None,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Dict(Vec<(Value, Value)>),
    /// No two items are equal. Nothing here reads their order.
    Set(Vec<Value>),
}

impl Value {
    /// `bool(value)`.
    /// The values and the letters it holds, and at least one.
    fn weight(&self) -> usize {
        1 + match self {
            Self::Str(text) => text.len() / 16,
            Self::List(items) | Self::Tuple(items) | Self::Set(items) => {
                items.iter().map(Self::weight).sum()
            }
            Self::Dict(entries) => entries
                .iter()
                .map(|(key, value)| key.weight() + value.weight())
                .sum(),
            _ => 0,
        }
    }

    fn truth(&self) -> bool {
        match self {
            Self::None => false,
            Self::Bool(value) => *value,
            Self::Int(value) => *value != 0,
            Self::Float(value) => *value != 0.0,
            Self::Str(text) => !text.is_empty(),
            Self::List(items) | Self::Tuple(items) | Self::Set(items) => !items.is_empty(),
            Self::Dict(entries) => !entries.is_empty(),
        }
    }

    /// Whether the value is or holds something that can be changed in place.
    fn holds_container(&self) -> bool {
        match self {
            Self::List(_) | Self::Dict(_) | Self::Set(_) => true,
            Self::Tuple(items) => items.iter().any(Self::holds_container),
            _ => false,
        }
    }

    /// The number a number or a `bool` stands for.
    fn number(&self) -> Option<Number> {
        match self {
            Self::Bool(value) => Some(Number::Int(i128::from(*value))),
            Self::Int(value) => Some(Number::Int(*value)),
            Self::Float(value) => Some(Number::Float(*value)),
            _ => None,
        }
    }

    /// `self == other`. `None` where a `nan` or a rounded integer decides.
    fn equals(&self, other: &Self) -> Option<bool> {
        if let (Some(left), Some(right)) = (self.number(), other.number()) {
            return left.compare(right).map(|order| order.is_eq());
        }
        let all = |left: &[Self], right: &[Self]| {
            if left.len() != right.len() {
                return Some(false);
            }
            let mut same = true;
            for (left, right) in left.iter().zip(right) {
                same &= left.equals(right)?;
            }
            Some(same)
        };
        match (self, other) {
            (Self::None, Self::None) => Some(true),
            (Self::Str(left), Self::Str(right)) => Some(left == right),
            (Self::List(left), Self::List(right)) | (Self::Tuple(left), Self::Tuple(right)) => {
                all(left, right)
            }
            (Self::Dict(left), Self::Dict(right)) => {
                if left.len() != right.len() {
                    return Some(false);
                }
                let mut same = true;
                for (key, value) in left {
                    same &= match entry(right, key)? {
                        Some(held) => held.equals(value)?,
                        None => false,
                    };
                }
                Some(same)
            }
            (Self::Set(left), Self::Set(right)) => {
                Some(left.len() == right.len() && gathered::within(left, right)?)
            }
            _ => Some(false),
        }
    }

    /// `repr(self)` for the kinds a message shows.
    fn repr(&self) -> Option<String> {
        let list = |items: &[Self]| -> Option<String> {
            Some(
                items
                    .iter()
                    .map(Self::repr)
                    .collect::<Option<Vec<_>>>()?
                    .join(", "),
            )
        };
        Some(match self {
            Self::None => "None".to_string(),
            Self::Bool(true) => "True".to_string(),
            Self::Bool(false) => "False".to_string(),
            Self::Int(value) => value.to_string(),
            Self::Float(value) => float_text(*value)?,
            Self::Str(text) => {
                if text.contains(|letter: char| letter == '\\' || letter.is_ascii_control()) {
                    return None;
                }
                match (text.contains('\''), text.contains('"')) {
                    (false, _) => format!("'{text}'"),
                    (true, false) => format!("\"{text}\""),
                    (true, true) => return None,
                }
            }
            Self::List(items) => format!("[{}]", list(items)?),
            Self::Tuple(items) if items.len() == 1 => format!("({},)", list(items)?),
            Self::Tuple(items) => format!("({})", list(items)?),
            Self::Dict(entries) => {
                let entries = entries
                    .iter()
                    .map(|(key, value)| Some(format!("{}: {}", key.repr()?, value.repr()?)))
                    .collect::<Option<Vec<_>>>()?;
                format!("{{{}}}", entries.join(", "))
            }
            Self::Set(_) => return None,
        })
    }

    /// `str(self)`.
    fn display(&self) -> Option<String> {
        match self {
            Self::Str(text) => Some(text.clone()),
            other => other.repr(),
        }
    }
}

/// `repr` of a float written without an exponent.
fn float_text(value: f64) -> Option<String> {
    (value == 0.0 || (1e-4..1e15).contains(&value.abs())).then(|| format!("{value:?}"))
}

/// The value `key` holds, after comparing it with every key. Python raises for
/// a key that holds a list.
fn entry<'v>(entries: &'v [(Value, Value)], key: &Value) -> Option<Option<&'v Value>> {
    let mut found = None;
    for (known, value) in entries {
        if known.equals(key)? {
            found = Some(value);
        }
    }
    (!key.holds_container()).then_some(found)
}

#[derive(Clone, Copy, Debug)]
enum Number {
    Int(i128),
    Float(f64),
}

impl Number {
    /// The value as a float, when it is exactly one.
    fn float(self) -> Option<f64> {
        match self {
            Self::Int(value) => (value.unsigned_abs() <= 1 << 53).then_some(value as f64),
            Self::Float(value) => value.is_finite().then_some(value),
        }
    }

    fn compare(self, other: Self) -> Option<std::cmp::Ordering> {
        match (self, other) {
            (Self::Int(left), Self::Int(right)) => Some(left.cmp(&right)),
            (left, right) => left.float()?.partial_cmp(&right.float()?),
        }
    }
}

/// The parts of a `def` or `async def` a run needs.
#[derive(Clone, Copy)]
struct Function<'a> {
    args: &'a ast::Arguments,
    body: &'a [Stmt],
    range: ast::text_size::TextRange,
}

impl<'a> Function<'a> {
    fn of(function: &'a ast::StmtFunctionDef) -> Self {
        Self {
            args: &function.args,
            body: &function.body,
            range: function.range,
        }
    }
}

/// What a module's top level gives its functions.
struct Module<'a> {
    functions: BTreeMap<&'a str, Function<'a>>,
    /// `async def` functions. A call inside the module gives a coroutine,
    /// which is not read; a test that awaits one gets its result.
    coroutines: BTreeMap<&'a str, Function<'a>>,
    classes: BTreeMap<&'a str, methods::Class<'a>>,
    /// Names the module binds once, to an expression.
    constants: BTreeMap<&'a str, &'a Expr>,
    /// Those of them that hold a dict the module only reads.
    tables: BTreeSet<&'a str>,
    /// Names the module binds once, to `math` or to a function of it.
    math: BTreeMap<&'a str, Math<'a>>,
    names: ModuleBindingFacts,
    /// Where the changed line stands, and whether a run came to it.
    changed_line: std::ops::Range<usize>,
    ran_change: std::cell::Cell<bool>,
}

/// What an import of the standard module `math` gives a name.
#[derive(Clone, Copy)]
enum Math<'a> {
    Module,
    Function(&'a str),
}

impl<'a> Module<'a> {
    fn read(source: &str, body: &'a [Stmt]) -> Self {
        let names = ModuleBindingFacts::of(source, body);
        let mut functions = BTreeMap::new();
        let mut coroutines = BTreeMap::new();
        let mut classes = BTreeMap::new();
        let mut constants = BTreeMap::new();
        let mut math = BTreeMap::new();
        for statement in body {
            match statement {
                Stmt::FunctionDef(function)
                    if names.bound_once(function.name.as_str())
                        && function.decorator_list.is_empty() =>
                {
                    functions.insert(function.name.as_str(), Function::of(function));
                }
                Stmt::AsyncFunctionDef(function)
                    if names.bound_once(function.name.as_str())
                        && function.decorator_list.is_empty() =>
                {
                    let read = Function {
                        args: &function.args,
                        body: &function.body,
                        range: function.range,
                    };
                    coroutines.insert(function.name.as_str(), read);
                }
                Stmt::ClassDef(class) => {
                    if let Some(read) = methods::Class::read(class, body, &names) {
                        classes.insert(class.name.as_str(), read);
                    }
                }
                Stmt::Assign(assign) => {
                    if let [Expr::Name(name)] = assign.targets.as_slice()
                        && names.bound_once(name.id.as_str())
                    {
                        constants.insert(name.id.as_str(), assign.value.as_ref());
                    }
                }
                Stmt::AnnAssign(assign) => {
                    if let (Expr::Name(name), Some(value)) = (assign.target.as_ref(), &assign.value)
                        && names.bound_once(name.id.as_str())
                    {
                        constants.insert(name.id.as_str(), value.as_ref());
                    }
                }
                Stmt::Import(import) => {
                    for import in &import.names {
                        let alias = import.asname.as_ref().unwrap_or(&import.name).as_str();
                        if import.name.as_str() == "math" && names.bound_once(alias) {
                            math.insert(alias, Math::Module);
                        }
                    }
                }
                Stmt::ImportFrom(import)
                    if import
                        .module
                        .as_ref()
                        .is_some_and(|name| name.as_str() == "math")
                        && import.level.is_none_or(|level| level.to_u32() == 0) =>
                {
                    for import in &import.names {
                        let alias = import.asname.as_ref().unwrap_or(&import.name).as_str();
                        if names.bound_once(alias) {
                            math.insert(alias, Math::Function(import.name.as_str()));
                        }
                    }
                }
                _ => {}
            }
        }
        Self {
            functions,
            coroutines,
            classes,
            tables: tables::only_read(body, &constants),
            constants,
            math,
            names,
            changed_line: 0..0,
            ran_change: std::cell::Cell::new(false),
        }
    }

    /// Notes that a run comes to `statement`. A block counts by its head: the
    /// statements inside it are run one by one.
    fn comes_to(&self, statement: &Stmt) {
        let start = statement.range().start();
        let end = match statement {
            Stmt::If(branch) => branch.test.range().end(),
            Stmt::While(looped) => looped.test.range().end(),
            Stmt::For(each) => each.iter.range().end(),
            // Its handlers count where one is asked.
            Stmt::Try(_) => return,
            _ => statement.range().end(),
        };
        self.runs(usize::from(start)..usize::from(end));
    }

    /// Notes that a run comes to the code in `range`.
    fn runs(&self, range: std::ops::Range<usize>) {
        if range.start < self.changed_line.end && range.end > self.changed_line.start {
            self.ran_change.set(true);
        }
    }
}

/// How a block ends.
enum Exit {
    Returned(Value),
    Broke,
    Continued,
    Through,
}

type Names = BTreeMap<String, Value>;

/// One version's run for one test.
struct Run<'m, 'a> {
    module: &'m Module<'a>,
    steps: usize,
    calls: usize,
    nesting: usize,
    copied: usize,
    /// The locals that running loops walk over.
    walked: Vec<String>,
    /// What the run raised, until an `except` takes it.
    raised: Option<Raised>,
    /// What the handlers that run now took, and the names they gave it.
    caught: Vec<(Option<String>, Raised)>,
    /// The constants, functions and built-ins read so far; the caller asks
    /// whether a test changes one.
    read: BTreeSet<String>,
}

impl<'m, 'a> Run<'m, 'a> {
    fn new(module: &'m Module<'a>) -> Self {
        Self {
            module,
            steps: 0,
            calls: 0,
            nesting: 0,
            copied: 0,
            walked: Vec::new(),
            raised: None,
            caught: Vec::new(),
            read: BTreeSet::new(),
        }
    }

    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= STEP_LIMIT).then_some(())
    }

    /// How a run ends that returned this, or stopped.
    fn end(&mut self, returned: Option<Value>) -> Option<Answer> {
        match returned {
            Some(value) => Some(Answer::Returned(value)),
            None => self.raised.take().map(Answer::Raised),
        }
    }

    /// The result of the module's function `name`.
    fn call(
        &mut self,
        name: &str,
        positional: Vec<Value>,
        keywords: Vec<(String, Value)>,
    ) -> Option<Value> {
        let function = *self.module.functions.get(name)?;
        self.run_function(&function, None, &mut Names::new(), &(positional, keywords))
    }

    /// Runs `function` with the names `names` holds beside its parameters. A
    /// method's `object` is not an argument.
    fn run_function(
        &mut self,
        function: &Function<'_>,
        object: Option<&str>,
        names: &mut Names,
        (positional, keywords): &(Vec<Value>, Vec<(String, Value)>),
    ) -> Option<Value> {
        let arguments = function.args;
        if arguments.vararg.is_some() || arguments.kwarg.is_some() || self.calls >= MAX_CALLS {
            return None;
        }
        let parameters: Vec<&str> = arguments
            .posonlyargs
            .iter()
            .chain(&arguments.args)
            .chain(&arguments.kwonlyargs)
            .map(|parameter| parameter.def.arg.as_str())
            .collect();
        // A module constant of the object's name would stand in for it.
        if object.is_some_and(|object| !self.module.names.unbound(object)) {
            return None;
        }
        let mut positional = positional.iter().cloned();
        let mut keywords = keywords.clone();
        let by_position = arguments.posonlyargs.iter().chain(&arguments.args);
        let only_position = arguments.posonlyargs.len();
        for (at, parameter) in by_position.chain(&arguments.kwonlyargs).enumerate() {
            let name = parameter.def.arg.as_str();
            if at == 0 && object.is_some() {
                continue;
            }
            let by_keyword_only = at >= only_position + arguments.args.len();
            let given = if by_keyword_only {
                None
            } else {
                positional.next()
            };
            let named = keywords
                .iter()
                .position(|(keyword, _)| keyword == name)
                .filter(|_| at >= only_position)
                .map(|at| keywords.remove(at).1);
            let value = match (given, named) {
                (Some(_), Some(_)) => return None,
                (Some(value), None) | (None, Some(value)) => value,
                // A default is read where the function is defined.
                (None, None) => self.value(parameter.default.as_deref()?, &Names::new())?,
            };
            names.insert(name.to_string(), value);
        }
        if positional.next().is_some() || !keywords.is_empty() {
            return None;
        }
        // Python decides which names are local before it runs the body.
        let locals = Locals {
            bound: body_bound_names(function.body)?,
            grown: growing::grown_names(function.body, &parameters, &self.module.names),
        };
        self.calls += 1;
        let walked = std::mem::take(&mut self.walked);
        let exit = self.block(function.body, names, &locals);
        self.walked = walked;
        self.calls -= 1;
        match exit? {
            Exit::Returned(value) => Some(value),
            Exit::Through => Some(Value::None),
            Exit::Broke | Exit::Continued => None,
        }
    }

    fn block(&mut self, body: &[Stmt], names: &mut Names, locals: &Locals) -> Option<Exit> {
        for statement in body {
            self.step()?;
            self.module.comes_to(statement);
            match statement {
                Stmt::Return(returned) => {
                    let value = match &returned.value {
                        Some(value) => self.local_value(value, names, locals)?,
                        None => Value::None,
                    };
                    return Some(Exit::Returned(value));
                }
                Stmt::Assign(assign) => {
                    if let [Expr::Subscript(place)] = assign.targets.as_slice() {
                        self.store(place, None, &assign.value, names, locals)?;
                        continue;
                    }
                    let value = self.local_value(&assign.value, names, locals)?;
                    for target in &assign.targets {
                        bind(target, value.clone(), names)?;
                    }
                }
                Stmt::AnnAssign(assign) => {
                    if let Some(value) = &assign.value {
                        let value = self.local_value(value, names, locals)?;
                        bind(&assign.target, value, names)?;
                    }
                }
                Stmt::AugAssign(assign) => {
                    if let Expr::Subscript(place) = assign.target.as_ref() {
                        self.store(place, Some(&assign.op), &assign.value, names, locals)?;
                        continue;
                    }
                    let Expr::Name(target) = assign.target.as_ref() else {
                        return None;
                    };
                    let name = target.id.as_str();
                    // `+=` changes a list in place, under its other names too.
                    if matches!(
                        names.get(name)?,
                        Value::List(_) | Value::Dict(_) | Value::Set(_)
                    ) {
                        if !matches!(assign.op, ast::Operator::Add) {
                            return None;
                        }
                        let more = self.walked_value(&assign.value, names, locals)?;
                        self.grow_by(name, more, names, locals)?;
                        continue;
                    }
                    let held = self.copy(names.get(name)?)?;
                    let more = self.local_value(&assign.value, names, locals)?;
                    let value = self.arithmetic(&assign.op, held, more)?;
                    if matches!(&value, Value::Str(text) if text.len() > MAX_SIZE) {
                        return None;
                    }
                    names.insert(name.to_string(), value);
                }
                Stmt::If(branch) => {
                    let taken = self.local_value(&branch.test, names, locals)?.truth();
                    let body = if taken { &branch.body } else { &branch.orelse };
                    match self.block(body, names, locals)? {
                        Exit::Through => {}
                        left => return Some(left),
                    }
                }
                Stmt::For(each) => {
                    let items = match self.walked_value(&each.iter, names, locals)? {
                        Value::List(items) | Value::Tuple(items) => items,
                        Value::Str(text) => letters(&text),
                        Value::Dict(entries) => entries.into_iter().map(|(key, _)| key).collect(),
                        _ => return None,
                    };
                    let outer = self.walked.len();
                    walk_expr(&each.iter, &mut |part| {
                        if let Expr::Name(name) = part {
                            self.walked.push(name.id.to_string());
                        }
                    });
                    let mut broke = false;
                    for item in items {
                        self.step()?;
                        bind(&each.target, item, names)?;
                        match self.block(&each.body, names, locals)? {
                            Exit::Returned(value) => return Some(Exit::Returned(value)),
                            Exit::Broke => {
                                broke = true;
                                break;
                            }
                            Exit::Continued | Exit::Through => {}
                        }
                    }
                    self.walked.truncate(outer);
                    if !broke {
                        match self.block(&each.orelse, names, locals)? {
                            Exit::Through => {}
                            left => return Some(left),
                        }
                    }
                }
                Stmt::While(looped) => {
                    let mut broke = false;
                    while self.local_value(&looped.test, names, locals)?.truth() {
                        self.step()?;
                        match self.block(&looped.body, names, locals)? {
                            Exit::Returned(value) => return Some(Exit::Returned(value)),
                            Exit::Broke => {
                                broke = true;
                                break;
                            }
                            Exit::Continued | Exit::Through => {}
                        }
                    }
                    if !broke {
                        match self.block(&looped.orelse, names, locals)? {
                            Exit::Through => {}
                            left => return Some(left),
                        }
                    }
                }
                Stmt::Break(_) => return Some(Exit::Broke),
                Stmt::Continue(_) => return Some(Exit::Continued),
                Stmt::Expr(expression) => {
                    if !matches!(expression.value.as_ref(), Expr::Constant(_)) {
                        if growing::is_method_call(&expression.value) {
                            self.grow(&expression.value, names, locals)?;
                        } else {
                            self.local_value(&expression.value, names, locals)?;
                        }
                    }
                }
                Stmt::Pass(_) => {}
                Stmt::Try(tried) => match self.tried(tried, names, locals)? {
                    Exit::Through => {}
                    left => return Some(left),
                },
                Stmt::Assert(assert) => {
                    if !self.local_value(&assert.test, names, locals)?.truth() {
                        let message = match &assert.msg {
                            Some(message) => Some(self.local_value(message, names, locals)?),
                            None => None,
                        };
                        self.raised = Some(Raised::by_assert(message));
                        return None;
                    }
                }
                Stmt::Raise(raise) => {
                    self.raised = Some(self.exception(raise, names, locals)?);
                    return None;
                }
                _ => return None,
            }
        }
        Some(Exit::Through)
    }

    /// The items a loop walks over. A generator reads its names while the loop
    /// runs, when they may hold something else.
    fn walked_value(&mut self, expression: &Expr, names: &Names, locals: &Locals) -> Option<Value> {
        if locals.unbound(expression, names) || matches!(expression, Expr::GeneratorExp(_)) {
            return None;
        }
        self.items(expression, names)
    }

    /// A copy of what a name holds, within the run's budget.
    fn copy(&mut self, held: &Value) -> Option<Value> {
        self.copied += held.weight();
        (self.copied <= MAX_COPIED).then(|| held.clone())
    }

    fn local_value(&mut self, expression: &Expr, names: &Names, locals: &Locals) -> Option<Value> {
        // A local read before it is bound raises, whatever the module holds.
        if locals.unbound(expression, names) {
            return None;
        }
        self.value(expression, names)
    }

    fn value(&mut self, expression: &Expr, names: &Names) -> Option<Value> {
        self.step()?;
        if self.nesting >= MAX_NESTING {
            return None;
        }
        self.nesting += 1;
        let value = self.node(expression, names);
        self.nesting -= 1;
        value.filter(|value| match value {
            Value::Str(text) => text.len() <= MAX_SIZE,
            Value::List(items) | Value::Tuple(items) | Value::Set(items) => items.len() <= MAX_SIZE,
            Value::Dict(entries) => entries.len() <= MAX_SIZE,
            _ => true,
        })
    }

    fn node(&mut self, expression: &Expr, names: &Names) -> Option<Value> {
        match expression {
            Expr::Constant(constant) => match &constant.value {
                Constant::None => Some(Value::None),
                Constant::Bool(value) => Some(Value::Bool(*value)),
                Constant::Int(value) => value.to_string().parse().ok().map(Value::Int),
                Constant::Float(value) => value.is_finite().then_some(Value::Float(*value)),
                Constant::Str(text) => text.is_ascii().then(|| Value::Str(text.clone())),
                _ => None,
            },
            Expr::Name(name) => {
                let name = name.id.as_str();
                if let Some(value) = names.get(name) {
                    return self.copy(value);
                }
                let constant = *self.module.constants.get(name)?;
                self.read.insert(name.to_string());
                let value = self.value(constant, &Names::new())?;
                // Any code may change a module's list or dict after its
                // definition, except a dict that is only read.
                let still = match &value {
                    Value::Dict(entries) => {
                        self.module.tables.contains(name)
                            && !entries.iter().any(|(_, value)| value.holds_container())
                    }
                    value => !value.holds_container(),
                };
                still.then_some(value)
            }
            Expr::Attribute(attribute) => self.attribute(attribute, names),
            Expr::List(list) => self.values(&list.elts, names).map(Value::List),
            Expr::Tuple(tuple) => self.values(&tuple.elts, names).map(Value::Tuple),
            Expr::Dict(dict) => {
                let mut entries: Vec<(Value, Value)> = Vec::new();
                for (key, value) in dict.keys.iter().zip(&dict.values) {
                    let Some(key) = key else {
                        // `**other`
                        let Value::Dict(more) = self.value(value, names)? else {
                            return None;
                        };
                        gathered::merge(&mut entries, more)?;
                        continue;
                    };
                    let key = self.value(key, names)?;
                    if key.holds_container() || matches!(key, Value::Tuple(_)) {
                        return None;
                    }
                    let value = self.value(value, names)?;
                    gathered::put(&mut entries, key, value)?;
                }
                Some(Value::Dict(entries))
            }
            Expr::UnaryOp(unary) => {
                let value = self.value(&unary.operand, names)?;
                match unary.op {
                    ast::UnaryOp::Not => Some(Value::Bool(!value.truth())),
                    ast::UnaryOp::USub => match value.number()? {
                        Number::Int(value) => value.checked_neg().map(Value::Int),
                        Number::Float(value) => Some(Value::Float(-value)),
                    },
                    ast::UnaryOp::UAdd => match value.number()? {
                        Number::Int(value) => Some(Value::Int(value)),
                        Number::Float(value) => Some(Value::Float(value)),
                    },
                    ast::UnaryOp::Invert => match value {
                        Value::Int(value) => Some(Value::Int(!value)),
                        _ => None,
                    },
                }
            }
            Expr::BoolOp(operation) => {
                let ends_on = matches!(operation.op, ast::BoolOp::Or);
                let mut last = None;
                for operand in &operation.values {
                    let value = self.value(operand, names)?;
                    let done = value.truth() == ends_on;
                    last = Some(value);
                    if done {
                        break;
                    }
                }
                last
            }
            Expr::BinOp(binary) => {
                let left = self.value(&binary.left, names)?;
                let right = self.value(&binary.right, names)?;
                self.arithmetic(&binary.op, left, right)
            }
            Expr::Compare(compare) => {
                let mut left = self.value(&compare.left, names)?;
                for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                    let right = self.value(right, names)?;
                    if !builtins::compare(op, &left, &right)? {
                        return Some(Value::Bool(false));
                    }
                    left = right;
                }
                Some(Value::Bool(true))
            }
            Expr::IfExp(choice) => {
                if self.value(&choice.test, names)?.truth() {
                    self.value(&choice.body, names)
                } else {
                    self.value(&choice.orelse, names)
                }
            }
            Expr::JoinedStr(joined) => {
                let mut text = String::new();
                for part in &joined.values {
                    match part {
                        Expr::FormattedValue(part)
                            if matches!(
                                part.conversion,
                                ast::ConversionFlag::None
                                    | ast::ConversionFlag::Str
                                    | ast::ConversionFlag::Repr
                            ) =>
                        {
                            let value = self.value(&part.value, names)?;
                            let value = match part.conversion {
                                ast::ConversionFlag::None => value,
                                ast::ConversionFlag::Repr => Value::Str(value.repr()?),
                                _ => Value::Str(value.display()?),
                            };
                            text.push_str(&match part.format_spec.as_deref() {
                                None => value.display()?,
                                Some(spec) => formats::formatted(&value, plain_text(spec)?)?,
                            });
                        }
                        Expr::Constant(_) => text.push_str(&self.value(part, names)?.display()?),
                        _ => return None,
                    }
                }
                Some(Value::Str(text))
            }
            Expr::Subscript(subscript) => {
                let of = self.value(&subscript.value, names)?;
                match subscript.slice.as_ref() {
                    Expr::Slice(slice) => {
                        let mut bound = |bound: &Option<Box<Expr>>| match bound {
                            None => Some(None),
                            Some(bound) => match self.value(bound, names)? {
                                Value::Int(value) => Some(Some(value)),
                                Value::None => Some(None),
                                _ => None,
                            },
                        };
                        let (lower, upper, step) = (
                            bound(&slice.lower)?,
                            bound(&slice.upper)?,
                            bound(&slice.step)?,
                        );
                        builtins::slice(of, lower, upper, step)
                    }
                    index => {
                        let index = self.value(index, names)?;
                        let item = builtins::item(&of, &index);
                        if item.is_none() {
                            self.raised = raised::by_lookup(&of, &index);
                        }
                        item
                    }
                }
            }
            Expr::Call(call) => self.call_expression(call, names),
            Expr::ListComp(list) => self
                .comprehension(&list.elt, &list.generators, names)
                .map(Value::List),
            Expr::Set(set) => gathered::set(self.values(&set.elts, names)?),
            Expr::SetComp(set) => {
                gathered::set(self.comprehension(&set.elt, &set.generators, names)?)
            }
            Expr::DictComp(dict) => {
                let pair = Expr::Tuple(ast::ExprTuple {
                    range: dict.range,
                    elts: vec![dict.key.as_ref().clone(), dict.value.as_ref().clone()],
                    ctx: ast::ExprContext::Load,
                });
                gathered::dict(self.comprehension(&pair, &dict.generators, names)?)
            }
            _ => None,
        }
    }

    fn arithmetic(&mut self, op: &ast::Operator, left: Value, right: Value) -> Option<Value> {
        if let Some(raised) = raised::by_division(op, &left, &right) {
            self.raised = Some(raised);
            return None;
        }
        builtins::arithmetic(op, left, right)
    }

    /// The items `[of for ...]` holds.
    fn comprehension(
        &mut self,
        of: &Expr,
        generators: &[ast::Comprehension],
        names: &Names,
    ) -> Option<Vec<Value>> {
        let Some((each, inner)) = generators.split_first() else {
            return self.value(of, names).map(|value| vec![value]);
        };
        if each.is_async {
            return None;
        }
        let items = match self.items(&each.iter, names)? {
            Value::List(items) | Value::Tuple(items) => items,
            Value::Str(text) => letters(&text),
            Value::Dict(entries) => entries.into_iter().map(|(key, _)| key).collect(),
            _ => return None,
        };
        // Its names end with it.
        let mut names = names.clone();
        let mut held = Vec::new();
        for item in items {
            self.step()?;
            bind(&each.target, item, &mut names)?;
            let mut kept = true;
            for condition in &each.ifs {
                kept = self.value(condition, &names)?.truth();
                if !kept {
                    break;
                }
            }
            if kept {
                held.extend(self.comprehension(of, inner, &names)?);
            }
            if held.len() > MAX_SIZE {
                return None;
            }
        }
        Some(held)
    }

    /// The value of an expression that is only walked once: a generator and a
    /// `range` give the list of their items.
    fn items(&mut self, expression: &Expr, names: &Names) -> Option<Value> {
        match expression {
            Expr::GeneratorExp(each) => self
                .comprehension(&each.elt, &each.generators, names)
                .map(Value::List),
            Expr::Call(call)
                if matches!(call.func.as_ref(), Expr::Name(name)
                    if name.id.as_str() == "range"
                        && !names.contains_key("range")
                        && self.module.names.unbound("range"))
                    && call.keywords.is_empty() =>
            {
                let bounds = self.values(&call.args, names)?;
                self.read.insert("range".to_string());
                builtins::range(&bounds).map(Value::List)
            }
            // A view is no list, so it only counts where it is walked.
            Expr::Call(call)
                if matches!(call.func.as_ref(), Expr::Attribute(view)
                    if matches!(view.attr.as_str(), "items" | "keys" | "values"))
                    && call.args.is_empty()
                    && call.keywords.is_empty() =>
            {
                let Expr::Attribute(view) = call.func.as_ref() else {
                    return None;
                };
                let Value::Dict(entries) = self.value(&view.value, names)? else {
                    return None;
                };
                let each = entries
                    .into_iter()
                    .map(|(key, value)| match view.attr.as_str() {
                        "keys" => key,
                        "values" => value,
                        _ => Value::Tuple(vec![key, value]),
                    });
                Some(Value::List(each.collect()))
            }
            Expr::Call(call) if self.pairs(call, names) => {
                let Expr::Name(name) = call.func.as_ref() else {
                    return None;
                };
                let name = name.id.as_str();
                let walked: Vec<Value> = call
                    .args
                    .iter()
                    .map(|argument| match argument {
                        // It would run between the loop's own statements.
                        Expr::GeneratorExp(_) => None,
                        // Only a sequence can be reversed.
                        Expr::Call(inner) if name == "reversed" && self.pairs(inner, names) => None,
                        argument => self.items(argument, names),
                    })
                    .collect::<Option<_>>()?;
                self.read.insert(name.to_string());
                builtins::paired(name, walked).map(Value::List)
            }
            other => self.value(other, names),
        }
    }

    /// Whether `call` is `enumerate(...)`, `zip(...)` or `reversed(...)`.
    fn pairs(&self, call: &ast::ExprCall, names: &Names) -> bool {
        matches!(call.func.as_ref(), Expr::Name(name)
            if matches!(name.id.as_str(), "enumerate" | "zip" | "reversed")
                && !names.contains_key(name.id.as_str())
                && self.module.names.unbound(name.id.as_str()))
            && call.keywords.is_empty()
    }

    fn values(&mut self, expressions: &[Expr], names: &Names) -> Option<Vec<Value>> {
        expressions
            .iter()
            .map(|expression| self.value(expression, names))
            .collect()
    }

    fn keywords(&mut self, call: &ast::ExprCall, names: &Names) -> Option<Vec<(String, Value)>> {
        call.keywords
            .iter()
            .map(|keyword| {
                Some((
                    keyword.arg.as_ref()?.to_string(),
                    self.value(&keyword.value, names)?,
                ))
            })
            .collect()
    }

    fn call_expression(&mut self, call: &ast::ExprCall, names: &Names) -> Option<Value> {
        match call.func.as_ref() {
            Expr::Name(name) => {
                let name = name.id.as_str();
                if names.contains_key(name) {
                    return None;
                }
                if name == "isinstance" && self.module.names.unbound(name) {
                    let [value, kinds] = call.args.as_slice() else {
                        return None;
                    };
                    if !call.keywords.is_empty() {
                        return None;
                    }
                    let value = self.value(value, names)?;
                    return self.is_instance(&value, kinds, names).map(Value::Bool);
                }
                let built_in =
                    self.module.names.unbound(name) && !self.module.functions.contains_key(name);
                let arguments = match call.args.split_first() {
                    // These walk their first argument and keep nothing of it.
                    Some((first, rest)) if built_in && builtins::walks(name, rest.len()) => {
                        let mut arguments = vec![self.items(first, names)?];
                        arguments.extend(self.values(rest, names)?);
                        arguments
                    }
                    _ => self.values(&call.args, names)?,
                };
                if self.module.functions.contains_key(name) {
                    let keywords = self.keywords(call, names)?;
                    self.read.insert(name.to_string());
                    return self.call(name, arguments, keywords);
                }
                if let Some(Math::Function(function)) = self.module.math.get(name)
                    && call.keywords.is_empty()
                {
                    self.read.insert(name.to_string());
                    self.read.insert((*function).to_string());
                    return builtins::math(function, &arguments);
                }
                if !self.module.names.unbound(name) {
                    return None;
                }
                self.read.insert(name.to_string());
                if !call.keywords.is_empty() {
                    return self.ordered(name, arguments, &call.keywords, names);
                }
                let value = builtins::function(name, &arguments);
                if value.is_none() {
                    self.raised = raised::by_function(name, &arguments);
                }
                value
            }
            Expr::Attribute(method) if call.keywords.is_empty() => {
                if let Expr::Name(module) = method.value.as_ref()
                    && !names.contains_key(module.id.as_str())
                    && let Some(Math::Module) = self.module.math.get(module.id.as_str())
                {
                    let arguments = self.values(&call.args, names)?;
                    self.read.insert(module.id.to_string());
                    self.read.insert(method.attr.to_string());
                    return builtins::math(method.attr.as_str(), &arguments);
                }
                let receiver = self.value(&method.value, names)?;
                let arguments = match call.args.as_slice() {
                    [each] if method.attr.as_str() == "join" => vec![self.items(each, names)?],
                    arguments => self.values(arguments, names)?,
                };
                builtins::method(&receiver, method.attr.as_str(), &arguments)
            }
            _ => None,
        }
    }

    /// `min`, `max` and `sorted` with `key=`, `default=` or `reverse=`.
    fn ordered(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        keywords: &[ast::Keyword],
        names: &Names,
    ) -> Option<Value> {
        let picks = matches!(name, "min" | "max");
        let none = |value: &Expr| matches!(value, Expr::Constant(constant) if matches!(constant.value, Constant::None));
        let several = arguments.len() > 1;
        let items = match arguments.as_slice() {
            [Value::List(items) | Value::Tuple(items)] if picks || name == "sorted" => {
                items.clone()
            }
            [_, _, ..] if picks => arguments,
            // Which of two items with one key comes first depends on the order
            // of the set.
            [Value::Set(items)]
                if keywords.iter().all(|keyword| {
                    let name = keyword.arg.as_ref();
                    name.is_some_and(|name| name.as_str() != "key")
                }) =>
            {
                items.clone()
            }
            _ => return None,
        };
        let mut keys = None;
        let mut default = None;
        let mut reversed = false;
        for keyword in keywords {
            match keyword.arg.as_ref()?.as_str() {
                "key" if none(&keyword.value) => {}
                "key" => {
                    let each = items.iter().cloned();
                    keys = Some(
                        each.map(|item| self.key(&keyword.value, item, names))
                            .collect::<Option<Vec<_>>>()?,
                    );
                }
                "default" if picks && !several => {
                    default = Some(self.value(&keyword.value, names)?);
                }
                "reverse" if name == "sorted" => {
                    reversed = self.value(&keyword.value, names)?.truth();
                }
                _ => return None,
            }
        }
        let keys = keys.unwrap_or_else(|| items.clone());
        if !picks {
            return builtins::sorted(&items, &keys, reversed).map(Value::List);
        }
        if items.is_empty() {
            return default;
        }
        builtins::best(name, &items, &keys)
    }

    /// The value `key=` gives one item: a function's name or a `lambda` with
    /// one plain parameter.
    fn key(&mut self, key: &Expr, item: Value, names: &Names) -> Option<Value> {
        match key {
            Expr::Name(function) => {
                let name = function.id.as_str();
                if names.contains_key(name) {
                    return None;
                }
                if self.module.functions.contains_key(name) {
                    self.read.insert(name.to_string());
                    return self.call(name, vec![item], Vec::new());
                }
                if !self.module.names.unbound(name) {
                    return None;
                }
                self.read.insert(name.to_string());
                builtins::function(name, &[item])
            }
            Expr::Lambda(lambda) => {
                let args = lambda.args.as_ref();
                let [only] = args.args.as_slice() else {
                    return None;
                };
                if only.default.is_some()
                    || !args.posonlyargs.is_empty()
                    || !args.kwonlyargs.is_empty()
                    || args.vararg.is_some()
                    || args.kwarg.is_some()
                {
                    return None;
                }
                let mut names = names.clone();
                names.insert(only.def.arg.to_string(), item);
                self.value(&lambda.body, &names)
            }
            _ => None,
        }
    }

    /// `isinstance(value, kinds)` for the built-in types.
    fn is_instance(&self, value: &Value, kinds: &Expr, names: &Names) -> Option<bool> {
        match kinds {
            Expr::Tuple(kinds) => {
                let mut any = false;
                for kind in &kinds.elts {
                    any |= self.is_instance(value, kind, names)?;
                }
                Some(any)
            }
            Expr::Name(kind) => {
                let kind = kind.id.as_str();
                if names.contains_key(kind) || !self.module.names.unbound(kind) {
                    return None;
                }
                Some(match kind {
                    "str" => matches!(value, Value::Str(_)),
                    "int" => matches!(value, Value::Int(_) | Value::Bool(_)),
                    "bool" => matches!(value, Value::Bool(_)),
                    "float" => matches!(value, Value::Float(_)),
                    "list" => matches!(value, Value::List(_)),
                    "tuple" => matches!(value, Value::Tuple(_)),
                    "dict" => matches!(value, Value::Dict(_)),
                    "set" => matches!(value, Value::Set(_)),
                    "bytes" | "complex" => false,
                    _ => return None,
                })
            }
            _ => None,
        }
    }
}

/// The names a function binds.
struct Locals {
    bound: Vec<String>,
    /// Those that may change in place.
    grown: BTreeSet<String>,
}

impl Locals {
    /// Whether `expression` may read a local that holds nothing yet.
    fn unbound(&self, expression: &Expr, names: &Names) -> bool {
        let mut unbound = false;
        walk_expr(expression, &mut |part| {
            if let Expr::Name(name) = part {
                unbound |= !names.contains_key(name.id.as_str())
                    && self.bound.iter().any(|bound| bound == name.id.as_str());
            }
        });
        unbound
    }
}

/// The text of a format specification without a replacement field.
fn plain_text(spec: &Expr) -> Option<&str> {
    let part = match spec {
        Expr::JoinedStr(joined) => match joined.values.as_slice() {
            [part] => part,
            _ => return None,
        },
        part => part,
    };
    match part {
        Expr::Constant(constant) => constant.value.as_str().map(String::as_str),
        _ => None,
    }
}

fn letters(text: &str) -> Vec<Value> {
    text.chars()
        .map(|letter| Value::Str(letter.to_string()))
        .collect()
}

/// `target = value` for a name or a tuple of names.
fn bind(target: &Expr, value: Value, names: &mut Names) -> Option<()> {
    match target {
        Expr::Name(name) => {
            names.insert(name.id.to_string(), value);
            Some(())
        }
        Expr::Attribute(attribute) => methods::bind_attribute(attribute, value, names),
        Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
            let (Value::List(items) | Value::Tuple(items)) = value else {
                return None;
            };
            if items.len() != elts.len() {
                return None;
            }
            for (target, item) in elts.iter().zip(items) {
                bind(target, item, names)?;
            }
            Some(())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
