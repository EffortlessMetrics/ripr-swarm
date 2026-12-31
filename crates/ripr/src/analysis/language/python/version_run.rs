//! Runs a function on the calls its tests make, once per version (#21137).
//!
//! `text = value.strip()` and then `if len(text) <= 3:` compares nothing the
//! call spells, so no textual rule ties `assert label(" abc ") == "short"` to
//! it. This module is a small interpreter: it runs the owner's straight-line
//! code, `if` statements and expressions over plain values, and [`witness`]
//! gives it a test's calls.
//!
//! A `raise` that names its exception ends a run with an [`Answer`] of its own,
//! as a return does. Everything outside the model is `None`: a `for` loop, `try`, `with`, an attribute, an import other than of `math`,
//! a write to anything but a local name, and any operation whose result here
//! could differ from Python's.
//! Values cannot be changed in place, so two names for one list are no
//! concern. Text is ASCII, where Python's case and whitespace rules agree
//! with Rust's.

use super::module_constants::{ModuleBindingFacts, body_bound_names, walk_expr};
use rustpython_parser::ast::{self, Constant, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet};

mod builtins;
mod equal_answers;
mod raised;
mod telling_input;
mod witness;

pub(super) use equal_answers::{equal_answers, forwarded_answers_alike};
use raised::{Answer, Raised};
use telling_input::Arguments;
use witness::Subject;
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
}

impl Value {
    /// The values and the letters it holds, and at least one.
    fn weight(&self) -> usize {
        1 + match self {
            Self::Str(text) => text.len() / 16,
            Self::List(items) | Self::Tuple(items) => items.iter().map(Self::weight).sum(),
            Self::Dict(entries) => entries
                .iter()
                .map(|(key, value)| key.weight() + value.weight())
                .sum(),
            _ => 0,
        }
    }

    /// `bool(value)`.
    fn truth(&self) -> bool {
        match self {
            Self::None => false,
            Self::Bool(value) => *value,
            Self::Int(value) => *value != 0,
            Self::Float(value) => *value != 0.0,
            Self::Str(text) => !text.is_empty(),
            Self::List(items) | Self::Tuple(items) => !items.is_empty(),
            Self::Dict(entries) => !entries.is_empty(),
        }
    }

    /// Whether the value is or holds something that can be changed in place.
    fn holds_container(&self) -> bool {
        match self {
            Self::List(_) | Self::Dict(_) => true,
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

/// What a module's top level gives its functions.
struct Module<'a> {
    functions: BTreeMap<&'a str, &'a ast::StmtFunctionDef>,
    /// Names the module binds once, to an expression.
    constants: BTreeMap<&'a str, &'a Expr>,
    /// Names the module binds once, to `math` or to a function of it.
    math: BTreeMap<&'a str, Math<'a>>,
    names: ModuleBindingFacts,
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
        let mut constants = BTreeMap::new();
        let mut math = BTreeMap::new();
        for statement in body {
            match statement {
                Stmt::FunctionDef(function)
                    if names.bound_once(function.name.as_str())
                        && function.decorator_list.is_empty() =>
                {
                    functions.insert(function.name.as_str(), function);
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
            constants,
            math,
            names,
        }
    }
}

/// How a block ends.
enum Exit {
    Returned(Value),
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
    /// What the run raised. Set where the run ends: nothing in the model
    /// catches an exception.
    raised: Option<Raised>,
    /// The constants, functions and built-ins read so far; the caller asks
    /// whether a test changes one.
    read: BTreeSet<String>,
    /// The function a test's own expression calls, and the calls made of it.
    subject: Option<Subject<'m, 'a>>,
    asked: Vec<(Arguments, Answer)>,
}

impl<'m, 'a> Run<'m, 'a> {
    fn new(module: &'m Module<'a>) -> Self {
        Self {
            module,
            steps: 0,
            calls: 0,
            nesting: 0,
            copied: 0,
            raised: None,
            read: BTreeSet::new(),
            subject: None,
            asked: Vec::new(),
        }
    }

    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= STEP_LIMIT).then_some(())
    }

    /// How a call of the module's function `name` ends.
    fn answer(
        &mut self,
        name: &str,
        positional: Vec<Value>,
        keywords: Vec<(String, Value)>,
    ) -> Option<Answer> {
        match self.call(name, positional, keywords) {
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
        let arguments = &function.args;
        if arguments.vararg.is_some() || arguments.kwarg.is_some() || self.calls >= MAX_CALLS {
            return None;
        }
        let mut names = Names::new();
        let mut positional = positional.into_iter();
        let mut keywords = keywords;
        let by_position = arguments.posonlyargs.iter().chain(&arguments.args);
        let only_position = arguments.posonlyargs.len();
        for (at, parameter) in by_position.chain(&arguments.kwonlyargs).enumerate() {
            let name = parameter.def.arg.as_str();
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
            bound: body_bound_names(&function.body)?,
        };
        self.calls += 1;
        let exit = self.block(&function.body, &mut names, &locals);
        self.calls -= 1;
        match exit? {
            Exit::Returned(value) => Some(value),
            Exit::Through => Some(Value::None),
        }
    }

    fn block(&mut self, body: &[Stmt], names: &mut Names, locals: &Locals) -> Option<Exit> {
        for statement in body {
            self.step()?;
            match statement {
                Stmt::Return(returned) => {
                    let value = match &returned.value {
                        Some(value) => self.local_value(value, names, locals)?,
                        None => Value::None,
                    };
                    return Some(Exit::Returned(value));
                }
                Stmt::Assign(assign) => {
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
                    let Expr::Name(target) = assign.target.as_ref() else {
                        return None;
                    };
                    let held = self.copy(names.get(target.id.as_str())?)?;
                    // `+=` changes a list in place, under its other names too.
                    if matches!(held, Value::List(_) | Value::Dict(_)) {
                        return None;
                    }
                    let more = self.local_value(&assign.value, names, locals)?;
                    let value = builtins::arithmetic(&assign.op, held, more)?;
                    if matches!(&value, Value::Str(text) if text.len() > MAX_SIZE) {
                        return None;
                    }
                    names.insert(target.id.to_string(), value);
                }
                Stmt::If(branch) => {
                    let taken = self.local_value(&branch.test, names, locals)?.truth();
                    let body = if taken { &branch.body } else { &branch.orelse };
                    if let Exit::Returned(value) = self.block(body, names, locals)? {
                        return Some(Exit::Returned(value));
                    }
                }
                Stmt::Expr(expression) => {
                    let Expr::Constant(_) = expression.value.as_ref() else {
                        return None;
                    };
                }
                Stmt::Pass(_) => {}
                Stmt::Raise(raise) => {
                    self.raised = Some(self.exception(raise, names, locals)?);
                    return None;
                }
                _ => return None,
            }
        }
        Some(Exit::Through)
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
            Value::List(items) | Value::Tuple(items) => items.len() <= MAX_SIZE,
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
                // Any code may change a module's list or dict after its definition.
                if value.holds_container() {
                    return None;
                }
                Some(value)
            }
            Expr::List(list) => self.values(&list.elts, names).map(Value::List),
            Expr::Tuple(tuple) => self.values(&tuple.elts, names).map(Value::Tuple),
            Expr::Dict(dict) => {
                let mut entries: Vec<(Value, Value)> = Vec::new();
                for (key, value) in dict.keys.iter().zip(&dict.values) {
                    let key = self.value(key.as_ref()?, names)?;
                    if matches!(key, Value::List(_) | Value::Dict(_) | Value::Tuple(_))
                        || entry(&entries, &key)?.is_some()
                    {
                        return None;
                    }
                    let value = self.value(value, names)?;
                    entries.push((key, value));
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
                    ast::UnaryOp::Invert => None,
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
                builtins::arithmetic(&binary.op, left, right)
            }
            Expr::Compare(compare) => {
                if let Some(same) = self.compare_sets(compare, names) {
                    return same;
                }
                let mut left = self.value(&compare.left, names)?;
                for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                    // `in {1, 2}`: a set is read only where it is searched.
                    let right = match right {
                        Expr::Set(set) if matches!(op, ast::CmpOp::In | ast::CmpOp::NotIn) => {
                            let items = Value::Tuple(self.values(&set.elts, names)?);
                            // Python hashes both, and raises for a list.
                            (!left.holds_container() && !items.holds_container())
                                .then_some(items)?
                        }
                        right => self.value(right, names)?,
                    };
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
                            if part.format_spec.is_none()
                                && matches!(
                                    part.conversion,
                                    ast::ConversionFlag::None
                                        | ast::ConversionFlag::Str
                                        | ast::ConversionFlag::Repr
                                ) =>
                        {
                            let value = self.value(&part.value, names)?;
                            text.push_str(&if part.conversion == ast::ConversionFlag::Repr {
                                value.repr()?
                            } else {
                                value.display()?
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
                        builtins::item(&of, &index)
                    }
                }
            }
            Expr::Call(call) => self.call_expression(call, names),
            Expr::ListComp(each) => self
                .items(&[&each.elt], &each.generators, names)
                .map(|items| Value::List(items.into_iter().flatten().collect())),
            Expr::DictComp(each) => {
                let mut entries: Vec<(Value, Value)> = Vec::new();
                for item in self.items(&[&each.key, &each.value], &each.generators, names)? {
                    let [key, value] = <[Value; 2]>::try_from(item).ok()?;
                    // A key given twice, or one Python cannot hash.
                    if key.holds_container() || entry(&entries, &key)?.is_some() {
                        return None;
                    }
                    entries.push((key, value));
                }
                Some(Value::Dict(entries))
            }
            _ => None,
        }
    }

    /// What a comprehension gives for each pass of its loops.
    fn items(
        &mut self,
        wanted: &[&Expr],
        loops: &[ast::Comprehension],
        names: &Names,
    ) -> Option<Vec<Vec<Value>>> {
        let Some((each, inner)) = loops.split_first() else {
            let item = wanted.iter().map(|part| self.value(part, names));
            return Some(vec![item.collect::<Option<_>>()?]);
        };
        if each.is_async {
            return None;
        }
        let (Value::List(over) | Value::Tuple(over)) = self.value(&each.iter, names)? else {
            return None;
        };
        let mut items = Vec::new();
        'over: for item in over {
            let mut names = names.clone();
            bind(&each.target, item, &mut names)?;
            for condition in &each.ifs {
                if !self.value(condition, &names)?.truth() {
                    continue 'over;
                }
            }
            items.extend(self.items(wanted, inner, &names)?);
            if items.len() > MAX_SIZE {
                return None;
            }
        }
        Some(items)
    }

    /// `{f(n) for n in (1, 2)} == {3, 4}`: two sets hold the same values.
    /// `None` for any other comparison.
    fn compare_sets(&mut self, compare: &ast::ExprCompare, names: &Names) -> Option<Option<Value>> {
        let ([op @ (ast::CmpOp::Eq | ast::CmpOp::NotEq)], [right]) =
            (compare.ops.as_slice(), compare.comparators.as_slice())
        else {
            return None;
        };
        let is_set = |side: &Expr| matches!(side, Expr::Set(_) | Expr::SetComp(_));
        if !is_set(&compare.left) || !is_set(right) {
            return None;
        }
        let mut held = |side: &Expr| match side {
            Expr::Set(set) => self.values(&set.elts, names),
            Expr::SetComp(each) => self
                .items(&[&each.elt], &each.generators, names)
                .map(|items| items.into_iter().flatten().collect()),
            _ => None,
        };
        let sides = held(&compare.left).zip(held(right));
        Some(sides.and_then(|(left, right)| {
            let hashed = |items: &[Value]| !items.iter().any(Value::holds_container);
            let within = |some: &[Value], all: &[Value]| {
                let mut every = true;
                for item in some {
                    let mut found = false;
                    for other in all {
                        found |= item.equals(other)?;
                    }
                    every &= found;
                }
                Some(every)
            };
            let same = (hashed(&left) && hashed(&right))
                .then(|| Some(within(&left, &right)? && within(&right, &left)?))??;
            Some(Value::Bool(same == matches!(op, ast::CmpOp::Eq)))
        }))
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
        if let Some(subject) = self.subject
            && subject.is_called(call, names)
        {
            let arguments = (self.values(&call.args, names)?, self.keywords(call, names)?);
            let (answer, read) = subject.answer(arguments.0.clone(), arguments.1.clone())?;
            self.read.extend(read);
            self.asked.push((arguments, answer.clone()));
            return match answer {
                Answer::Returned(value) => Some(value),
                Answer::Raised(_) => None,
            };
        }
        if let (Expr::Name(name), [Expr::GeneratorExp(each)]) =
            (call.func.as_ref(), call.args.as_slice())
            && matches!(
                name.id.as_str(),
                "all" | "any" | "list" | "max" | "min" | "sorted" | "sum" | "tuple"
            )
        {
            // These read the items in order and nothing else of it.
            let mut call = call.clone();
            call.args = vec![Expr::ListComp(ast::ExprListComp {
                range: each.range,
                elt: each.elt.clone(),
                generators: each.generators.clone(),
            })];
            return self.call_expression(&call, names);
        }
        match call.func.as_ref() {
            Expr::Name(name) => {
                let name = name.id.as_str();
                if names.contains_key(name) {
                    return None;
                }
                let arguments = self.values(&call.args, names)?;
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
                // `dict(a=1, b=2)`.
                if name == "dict" && call.args.is_empty() {
                    let entries = self.keywords(call, names)?;
                    self.read.insert(name.to_string());
                    return Some(Value::Dict(
                        entries
                            .into_iter()
                            .map(|(key, value)| (Value::Str(key), value))
                            .collect(),
                    ));
                }
                if !call.keywords.is_empty() {
                    return None;
                }
                self.read.insert(name.to_string());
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
                let arguments = self.values(&call.args, names)?;
                builtins::method(&receiver, method.attr.as_str(), &arguments)
            }
            _ => None,
        }
    }
}

/// The names a function binds.
struct Locals {
    bound: Vec<String>,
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

/// `target = value` for a name or a tuple of names.
fn bind(target: &Expr, value: Value, names: &mut Names) -> Option<()> {
    match target {
        Expr::Name(name) => {
            names.insert(name.id.to_string(), value);
            Some(())
        }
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
