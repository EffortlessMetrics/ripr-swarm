//! Runs a whole test over one version of the changed module. Values, operators,
//! built-ins and methods are the ones of `version_run.rs`; this file adds what
//! a test and a small class need around them: exceptions, loops and objects.
//! Anything else is [`Stop::Unread`], which decides nothing.

use crate::analysis::language::python::exception_variant::{
    builtin_exception_ancestors, builtin_exception_parent,
};
use crate::analysis::language::python::module_constants::walk_expr;
use crate::analysis::language::python::module_constants::{
    ModuleBindingFacts, assigned_attribute_targets, body_bound_names, module_literal_constants,
};
use crate::analysis::language::python::source_utils::SourceText;
use crate::analysis::language::python::version_run::{
    self, Module, Names, Number, Value, builtins, entry,
};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::collections::{BTreeMap, BTreeSet};

/// The deepest call nesting, the most evaluation steps of one test case, and
/// the longest string or list a run may build.
const MAX_DEPTH: usize = 24;
const MAX_STEPS: usize = 20_000;
const MAX_LENGTH: usize = 4096;

/// Dunder methods Python runs only for syntax this interpreter never models
/// on an instance (it reads every such use as unread), so a class may define
/// them and stay plain.
const UNUSED_DUNDERS: [&str; 24] = [
    "__repr__",
    "__str__",
    "__format__",
    "__eq__",
    "__ne__",
    "__lt__",
    "__le__",
    "__gt__",
    "__ge__",
    "__hash__",
    "__bool__",
    "__len__",
    "__iter__",
    "__next__",
    "__contains__",
    "__getitem__",
    "__setitem__",
    "__delitem__",
    "__add__",
    "__sub__",
    "__mul__",
    "__call__",
    "__enter__",
    "__exit__",
];

/// Builtins the interpreter gives their meaning.
pub(super) const BUILTINS: [&str; 19] = [
    "print",
    "len",
    "abs",
    "min",
    "max",
    "int",
    "str",
    "bool",
    "isinstance",
    "sum",
    "range",
    "any",
    "all",
    "float",
    "list",
    "tuple",
    "round",
    "sorted",
    "property",
];

#[derive(Clone, Debug)]
pub(super) enum Item {
    Plain(Value),
    /// A `range`, read only by iterating over it: it equals no list or tuple.
    Range(Vec<Value>),
    /// An instance of a plain class, by its place in [`Run::instances`].
    Instance(usize),
    /// The `self` of a test method: read only to call a helper method on it.
    TestCase,
}

pub(super) enum Stop {
    /// Something the interpreter does not model.
    Unread,
    /// An exception, with its message when it was built from plain text.
    Raised {
        class: String,
        message: Option<String>,
    },
}

type Step<T> = Result<T, Stop>;

fn read<T>(value: Option<T>) -> Step<T> {
    value.ok_or(Stop::Unread)
}

fn raised<T>(class: &str) -> Step<T> {
    Err(Stop::Raised {
        class: class.to_string(),
        message: None,
    })
}

enum Flow {
    Next,
    Return(Item),
    Break,
    Continue,
}

pub(super) struct Function {
    /// Parameter names, with the default a call may leave out.
    parameters: Vec<(String, Option<Expr>)>,
    body: Vec<Stmt>,
    /// Every name the body binds, so a read before the binding is unread
    /// rather than a module name.
    bound: BTreeSet<String>,
}

#[derive(Default)]
struct Class {
    methods: BTreeMap<String, Function>,
    properties: BTreeMap<String, Function>,
}

/// One side (before or after the edit) of the changed module.
pub(super) struct Program {
    functions: BTreeMap<String, Function>,
    classes: BTreeMap<String, Class>,
    /// Plain exception classes, with the one class each extends.
    exceptions: BTreeMap<String, String>,
    constants: BTreeMap<String, Item>,
    /// What the module binds: a builtin counts only while it is unbound.
    names: ModuleBindingFacts,
    /// Attributes the module assigns on anything but `self`. `Box.n =
    /// property(...)` puts a rule of its own behind every `self.n`.
    outside_writes: BTreeSet<String>,
}

impl Program {
    pub(super) fn of(source: &str, body: &[Stmt]) -> Self {
        let mut program = Self {
            functions: BTreeMap::new(),
            classes: BTreeMap::new(),
            exceptions: BTreeMap::new(),
            constants: BTreeMap::new(),
            names: ModuleBindingFacts::of(source, body),
            outside_writes: assigned_attribute_targets(body, &|attribute| {
                let own = matches!(attribute.value.as_ref(), Expr::Name(name)
                    if name.id.as_str() == "self");
                (!own).then(|| attribute.attr.to_string())
            })
            .into_iter()
            .collect(),
        };
        let facts = &program.names;
        for constant in module_literal_constants(&SourceText::new(source), body) {
            // Code elsewhere can change a list or dict in place.
            if let Some(value) =
                literal_text(&constant.value).filter(|value| !value.holds_container())
            {
                program.constants.insert(constant.name, Item::Plain(value));
            }
        }
        for statement in body {
            match statement {
                Stmt::FunctionDef(function)
                    if facts.bound_once(function.name.as_str())
                        && function.decorator_list.is_empty() =>
                {
                    if let Some(read) = function_of(source, function) {
                        program.functions.insert(function.name.to_string(), read);
                    }
                }
                Stmt::ClassDef(class) if facts.bound_once(class.name.as_str()) => {
                    let name = class.name.to_string();
                    if let Some(base) = plain_exception(class, facts, &program.exceptions) {
                        program.exceptions.insert(name, base);
                    } else if let Some(read) = plain_class(source, class, facts) {
                        program.classes.insert(name, read);
                    }
                }
                _ => {}
            }
        }
        program
    }

    /// The names a test may import and use.
    pub(super) fn entries(&self) -> impl Iterator<Item = &String> {
        self.functions
            .keys()
            .chain(self.classes.keys())
            .chain(self.exceptions.keys())
            .chain(self.constants.keys())
    }

    /// Whether an exception `class` is `expected` or derives from it.
    fn derives(&self, class: &str, expected: &str) -> bool {
        let mut current = class.to_string();
        for _ in 0..MAX_DEPTH {
            if current == expected {
                return true;
            }
            let parent = self
                .exceptions
                .get(&current)
                .cloned()
                .or_else(|| builtin_exception_parent(&current).map(str::to_string));
            match parent {
                Some(parent) => current = parent,
                None => return false,
            }
        }
        false
    }
}

/// The value of an expression that names and calls nothing.
fn literal(expr: &Expr) -> Option<Value> {
    let mut plain = true;
    walk_expr(expr, &mut |part| {
        plain &= !matches!(part, Expr::Name(_) | Expr::Call(_));
    });
    plain.then(|| version_run::Run::new(&Module::read("", &[])).value(expr, &Names::new()))?
}

pub(super) fn literal_text(text: &str) -> Option<Value> {
    use rustpython_parser::Parse;
    literal(&Expr::parse(text.trim(), "literal.py").ok()?)
}

/// Whether an annotation is only names, subscripts and unions of them, which
/// evaluate without calling anything.
fn inert_annotation(annotation: &Expr) -> bool {
    match annotation {
        Expr::Name(_) | Expr::Constant(_) => true,
        Expr::Attribute(attribute) => inert_annotation(&attribute.value),
        Expr::Subscript(subscript) => {
            inert_annotation(&subscript.value) && inert_annotation(&subscript.slice)
        }
        Expr::BinOp(binary) => {
            binary.op == ast::Operator::BitOr
                && inert_annotation(&binary.left)
                && inert_annotation(&binary.right)
        }
        Expr::Tuple(tuple) => tuple.elts.iter().all(inert_annotation),
        Expr::List(list) => list.elts.iter().all(inert_annotation),
        _ => false,
    }
}

/// Whether defining the function runs nothing but literals and annotations.
fn inert_signature(function: &ast::StmtFunctionDef) -> bool {
    let arguments = &function.args;
    arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .all(|argument| {
            argument
                .default
                .as_deref()
                .is_none_or(|default| literal(default).is_some())
                && argument
                    .def
                    .annotation
                    .as_deref()
                    .is_none_or(inert_annotation)
        })
        && [&arguments.vararg, &arguments.kwarg]
            .into_iter()
            .flatten()
            .all(|argument| argument.annotation.as_deref().is_none_or(inert_annotation))
        && function.returns.as_deref().is_none_or(inert_annotation)
}

/// The function a plain synchronous `def` is, or `None` for one the
/// interpreter does not run.
pub(super) fn function_of(source: &str, function: &ast::StmtFunctionDef) -> Option<Function> {
    let arguments = &function.args;
    if !inert_signature(function)
        || !arguments.posonlyargs.is_empty()
        || !arguments.kwonlyargs.is_empty()
        || arguments.vararg.is_some()
        || arguments.kwarg.is_some()
    {
        return None;
    }
    let range = function.range();
    let text = source.get(usize::from(range.start())..usize::from(range.end()))?;
    if lex(text, Mode::Module).any(|token| {
        matches!(
            token,
            Err(_)
                | Ok((
                    Tok::Yield
                        | Tok::Await
                        | Tok::ColonEqual
                        | Tok::Global
                        | Tok::Nonlocal
                        | Tok::Del,
                    _
                ))
        )
    }) {
        return None;
    }
    Some(Function {
        parameters: arguments
            .args
            .iter()
            .map(|argument| {
                (
                    argument.def.arg.to_string(),
                    argument.default.as_deref().cloned(),
                )
            })
            .collect(),
        bound: body_bound_names(&function.body)?.into_iter().collect(),
        body: function.body.clone(),
    })
}

/// `class Name(Base):` with a body of a docstring and `pass`, where `Base` is
/// an untouched builtin exception or another such class.
fn plain_exception(
    class: &ast::StmtClassDef,
    facts: &ModuleBindingFacts,
    known: &BTreeMap<String, String>,
) -> Option<String> {
    let [Expr::Name(base)] = class.bases.as_slice() else {
        return None;
    };
    let base = base.id.as_str();
    // The run knows an exception by its name alone, so `class ValueError` of
    // the module would answer for the built-in one, or for the two that end a
    // failed check.
    let name = class.name.as_str();
    if plain_builtin_exception(name) || matches!(name, "AssertionError" | "Failed") {
        return None;
    }
    let inert = class.body.iter().all(|statement| match statement {
        Stmt::Pass(_) => true,
        Stmt::Expr(docstring) => is_string(&docstring.value),
        _ => false,
    });
    (class.keywords.is_empty()
        && class.decorator_list.is_empty()
        && inert
        && (known.contains_key(base) || (plain_builtin_exception(base) && facts.unbound(base))))
    .then(|| base.to_string())
}

/// `Exception` and the builtin classes whose constructor accepts any
/// arguments and builds exactly the class it names.
fn plain_builtin_exception(name: &str) -> bool {
    name == "Exception" || builtin_exception_ancestors(name).is_some()
}

/// A class with no bases, whose body holds only a docstring, `pass`, bare
/// field annotations and `def`s that run nothing while the class is made.
fn plain_class(
    source: &str,
    class: &ast::StmtClassDef,
    facts: &ModuleBindingFacts,
) -> Option<Class> {
    if !class.bases.is_empty() || !class.keywords.is_empty() || !class.decorator_list.is_empty() {
        return None;
    }
    let mut read = Class::default();
    let mut seen = BTreeSet::new();
    for statement in &class.body {
        match statement {
            Stmt::Pass(_) => {}
            Stmt::Expr(docstring) if is_string(&docstring.value) => {}
            Stmt::AnnAssign(field)
                if field.value.is_none()
                    && matches!(field.target.as_ref(), Expr::Name(_))
                    && inert_annotation(&field.annotation) => {}
            Stmt::FunctionDef(function) => {
                let name = function.name.as_str();
                let known_dunder = name == "__init__" || UNUSED_DUNDERS.contains(&name);
                if (name.starts_with("__") && !known_dunder)
                    || !seen.insert(name.to_string())
                    || facts.may_assign_attribute(name)
                    || facts.may_rebind(name)
                    || !inert_signature(function)
                {
                    return None;
                }
                let table = match function.decorator_list.as_slice() {
                    [] => &mut read.methods,
                    [Expr::Name(decorator)]
                        if decorator.id.as_str() == "property" && facts.unbound("property") =>
                    {
                        &mut read.properties
                    }
                    _ => return None,
                };
                if let Some(function) =
                    function_of(source, function).filter(|read| !read.parameters.is_empty())
                {
                    table.insert(name.to_string(), function);
                } else if name == "__init__" {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(read)
}

fn is_string(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if matches!(constant.value, ast::Constant::Str(_)))
}

/// What the test's own names mean.
pub(super) struct TestNames<'a> {
    /// Import spellings of the changed module's entries.
    pub(super) spellings: &'a BTreeMap<String, String>,
    /// Builtins (exceptions included) the test's module leaves alone.
    pub(super) builtin: &'a dyn Fn(&str) -> bool,
    /// The plain functions and methods of the test's own file it may call.
    pub(super) helpers: &'a [TestHelper],
    /// `self` is a `unittest.TestCase`, whose assertion methods are its own.
    pub(super) unittest: bool,
}

/// A function of the test's own module, or a method of its own class.
pub(super) struct TestHelper {
    pub(super) name: String,
    pub(super) method: bool,
    pub(super) function: Function,
    pub(super) source: String,
}

/// Where a check is written: in the test itself (`None`) or in the helper
/// with this index, and its range there.
pub(super) type CheckPlace = (Option<usize>, TextRange);

/// How one run of a test ended.
#[derive(Debug, PartialEq)]
pub(super) enum Outcome {
    Passed,
    /// An exception left the test, or an assertion rejected what it saw; the
    /// place is the check that failed, when a check did.
    Failed(Option<CheckPlace>),
    Unread,
}

struct Instance {
    class: String,
    fields: BTreeMap<String, Item>,
}

/// The names of one running function; `test` marks code of the test's file,
/// and `helper` which helper of it runs.
struct Frame<'a> {
    names: BTreeMap<String, Item>,
    bound: &'a BTreeSet<String>,
    test: bool,
    helper: Option<usize>,
}

pub(super) struct Run<'a> {
    program: &'a Program,
    test: &'a TestNames<'a>,
    instances: Vec<Instance>,
    steps: usize,
    /// Every check the test passed, in order.
    pub(super) checks: Vec<CheckPlace>,
    /// The check that is being decided when an exception leaves the test.
    current: Option<CheckPlace>,
    /// Every module name and method the run used, builtins included.
    pub(super) visited: BTreeSet<String>,
}

impl<'a> Run<'a> {
    pub(super) fn new(program: &'a Program, test: &'a TestNames<'a>) -> Self {
        Self {
            program,
            test,
            instances: Vec::new(),
            steps: 0,
            checks: Vec::new(),
            current: None,
            visited: BTreeSet::new(),
        }
    }

    /// Runs the test body with `arguments` as its parameters.
    pub(super) fn test(
        &mut self,
        body: &[Stmt],
        arguments: BTreeMap<String, Item>,
        bound: &BTreeSet<String>,
    ) -> Outcome {
        let mut frame = Frame {
            names: arguments,
            bound,
            test: true,
            helper: None,
        };
        match self.block(body, &mut frame, 0) {
            Ok(_) => Outcome::Passed,
            Err(Stop::Unread) => Outcome::Unread,
            Err(Stop::Raised { .. }) => Outcome::Failed(self.current.take()),
        }
    }

    fn tick(&mut self) -> Step<()> {
        self.steps += 1;
        read((self.steps <= MAX_STEPS).then_some(()))
    }

    fn block(&mut self, body: &[Stmt], frame: &mut Frame<'_>, depth: usize) -> Step<Flow> {
        for statement in body {
            match self.statement(statement, frame, depth)? {
                Flow::Next => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Next)
    }

    fn statement(&mut self, statement: &Stmt, frame: &mut Frame<'_>, depth: usize) -> Step<Flow> {
        self.tick()?;
        match statement {
            Stmt::Pass(_) => {}
            Stmt::Break(_) => return Ok(Flow::Break),
            Stmt::Continue(_) => return Ok(Flow::Continue),
            Stmt::Expr(expression) => {
                self.evaluate(&expression.value, frame, depth)?;
            }
            Stmt::Return(statement) => {
                return Ok(Flow::Return(match &statement.value {
                    Some(value) => self.evaluate(value, frame, depth)?,
                    None => Item::Plain(Value::None),
                }));
            }
            Stmt::Assign(assign) => {
                let [target] = assign.targets.as_slice() else {
                    return Err(Stop::Unread);
                };
                let value = self.evaluate(&assign.value, frame, depth)?;
                self.store(target, value, frame, depth)?;
            }
            Stmt::AnnAssign(assign) => {
                // Python evaluates the annotation of an attribute target.
                if !inert_annotation(&assign.annotation) {
                    return Err(Stop::Unread);
                }
                let Some(value) = &assign.value else {
                    return matches!(assign.target.as_ref(), Expr::Name(_))
                        .then_some(Flow::Next)
                        .ok_or(Stop::Unread);
                };
                let value = self.evaluate(value, frame, depth)?;
                self.store(&assign.target, value, frame, depth)?;
            }
            Stmt::AugAssign(assign) => {
                if !matches!(assign.target.as_ref(), Expr::Name(_) | Expr::Attribute(_)) {
                    return Err(Stop::Unread);
                }
                let left = self.evaluate(&assign.target, frame, depth)?;
                let right = self.evaluate(&assign.value, frame, depth)?;
                // `+=` on a list changes the list every other name sees.
                if !matches!(&left, Item::Plain(value) if !value.holds_container()) {
                    return Err(Stop::Unread);
                }
                let value = binary(&assign.op, &left, &right)?;
                self.store(&assign.target, value, frame, depth)?;
            }
            Stmt::If(branch) => {
                let taken = if self.truth(&branch.test, frame, depth)? {
                    &branch.body
                } else {
                    &branch.orelse
                };
                return self.block(taken, frame, depth);
            }
            Stmt::While(repeat) => {
                while self.truth(&repeat.test, frame, depth)? {
                    self.tick()?;
                    match self.block(&repeat.body, frame, depth)? {
                        Flow::Next | Flow::Continue => {}
                        Flow::Break => return Ok(Flow::Next),
                        returned => return Ok(returned),
                    }
                }
                return self.block(&repeat.orelse, frame, depth);
            }
            Stmt::For(repeat) => {
                let values = self.iterate(&repeat.iter, frame, depth)?;
                for value in values {
                    self.tick()?;
                    self.store(&repeat.target, value, frame, depth)?;
                    match self.block(&repeat.body, frame, depth)? {
                        Flow::Next | Flow::Continue => {}
                        Flow::Break => return Ok(Flow::Next),
                        returned => return Ok(returned),
                    }
                }
                return self.block(&repeat.orelse, frame, depth);
            }
            Stmt::Raise(raise) => return self.raise(raise, frame, depth),
            Stmt::Assert(assert) => {
                let holds = if frame.test {
                    self.current = Some((frame.helper, assert.range));
                    self.asserted(&assert.test, frame, depth)?
                } else {
                    self.truth(&assert.test, frame, depth)?
                };
                if !holds {
                    return raised("AssertionError");
                }
                if frame.test {
                    self.current = None;
                    self.checks.push((frame.helper, assert.range));
                }
            }
            Stmt::With(context) if frame.test => return self.raises(context, frame, depth),
            _ => return Err(Stop::Unread),
        }
        Ok(Flow::Next)
    }

    /// `with pytest.raises(E):` or `with self.assertRaises(E):`, alone in its
    /// header, passes when its body ends in an `E` whose message matches.
    fn raises(
        &mut self,
        context: &ast::StmtWith,
        frame: &mut Frame<'_>,
        depth: usize,
    ) -> Step<Flow> {
        let [item] = context.items.as_slice() else {
            return Err(Stop::Unread);
        };
        let Expr::Call(call) = &item.context_expr else {
            return Err(Stop::Unread);
        };
        let pytest = matches!(call.func.as_ref(), Expr::Attribute(attribute)
            if attribute.attr.as_str() == "raises"
                && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "pytest"));
        let named = item
            .optional_vars
            .as_deref()
            .is_none_or(|name| matches!(name, Expr::Name(_)));
        let method = match call.func.as_ref() {
            Expr::Attribute(attribute) if self.test.unittest => {
                let on_self = matches!(attribute.value.as_ref(), Expr::Name(name)
                    if matches!(frame.names.get(name.id.as_str()), Some(Item::TestCase)));
                on_self.then_some(attribute.attr.as_str())
            }
            _ => None,
        };
        let (expected, regex) = match (method, call.args.as_slice()) {
            (None | Some("assertRaises"), [expected]) => (expected, None),
            (Some("assertRaisesRegex"), [expected, regex]) => (expected, Some(regex)),
            _ => return Err(Stop::Unread),
        };
        let own_pytest = pytest
            && (self.test.builtin)("pytest")
            && !frame.names.contains_key("pytest")
            && !frame.bound.contains("pytest");
        if !named || (method.is_none() && !own_pytest) {
            return Err(Stop::Unread);
        }
        match method {
            Some(method) => {
                if self.helper(method, true).is_some() {
                    return Err(Stop::Unread);
                }
                self.visited.insert(method.to_string());
            }
            None => {
                self.visited.insert("pytest".to_string());
                self.visited.insert("raises".to_string());
            }
        }
        let expected = match expected {
            Expr::Tuple(tuple) => tuple
                .elts
                .iter()
                .map(|class| self.exception_name(class, frame))
                .collect::<Option<Vec<_>>>(),
            class => self.exception_name(class, frame).map(|name| vec![name]),
        };
        let expected = read(expected)?;
        let regex = match (regex, call.keywords.as_slice()) {
            (regex, []) => regex,
            (None, [keyword]) if method.is_none() && keyword.arg.as_deref() == Some("match") => {
                Some(&keyword.value)
            }
            _ => return Err(Stop::Unread),
        };
        let pattern = match regex.map(literal) {
            None => None,
            Some(Some(Value::Str(pattern))) => Some(pattern),
            Some(_) => return Err(Stop::Unread),
        };
        let range = (frame.helper, call.range);
        let outcome = self.block(&context.body, frame, depth);
        match outcome {
            Ok(Flow::Next) => {
                self.current = Some(range);
                raised("Failed")
            }
            Ok(_) | Err(Stop::Unread) => Err(Stop::Unread),
            Err(Stop::Raised { class, message }) => {
                if self.current.is_some() {
                    // An assertion inside the block failed first.
                    return Err(Stop::Unread);
                }
                self.current = Some(range);
                if !expected
                    .iter()
                    .any(|expected| self.program.derives(&class, expected))
                {
                    return Err(Stop::Raised { class, message });
                }
                if let Some(pattern) = pattern {
                    let message = read(message)?;
                    if !read(plain_search(&pattern, &message))? {
                        return raised("AssertionError");
                    }
                }
                self.current = None;
                self.checks.push(range);
                Ok(Flow::Next)
            }
        }
    }

    /// The exception class a name means where it is written.
    fn exception_name(&mut self, class: &Expr, frame: &Frame<'_>) -> Option<String> {
        let Expr::Name(name) = class else {
            return None;
        };
        let name = name.id.as_str();
        if frame.names.contains_key(name) || frame.bound.contains(name) {
            return None;
        }
        let target = if frame.test {
            match self.test.spellings.get(name) {
                Some(target) => target.as_str(),
                None if (self.test.builtin)(name) && plain_builtin_exception(name) => {
                    self.visited.insert(name.to_string());
                    return Some(name.to_string());
                }
                None => return None,
            }
        } else {
            name
        };
        self.visited.insert(target.to_string());
        if self.program.exceptions.contains_key(target) {
            return Some(target.to_string());
        }
        (!frame.test && plain_builtin_exception(target) && self.program.names.unbound(target))
            .then(|| target.to_string())
    }

    fn raise(&mut self, raise: &ast::StmtRaise, frame: &mut Frame<'_>, depth: usize) -> Step<Flow> {
        let plain_cause = raise.cause.as_deref().is_none_or(
            |cause| matches!(cause, Expr::Constant(constant) if constant.value.is_none()),
        );
        let exception = read(raise.exc.as_deref().filter(|_| plain_cause))?;
        let (class, message) = match exception {
            Expr::Call(call) if call.keywords.is_empty() => {
                let class = read(self.exception_name(&call.func, frame))?;
                let mut arguments = Vec::new();
                for argument in &call.args {
                    arguments.push(self.evaluate(argument, frame, depth)?);
                }
                let message = match arguments.as_slice() {
                    [] => Some(String::new()),
                    // `str(KeyError("x"))` quotes the key.
                    [argument] if !self.program.derives(&class, "KeyError") => display(argument),
                    _ => None,
                };
                (class, message)
            }
            Expr::Name(_) => (
                read(self.exception_name(exception, frame))?,
                Some(String::new()),
            ),
            _ => return Err(Stop::Unread),
        };
        Err(Stop::Raised { class, message })
    }

    fn store(
        &mut self,
        target: &Expr,
        value: Item,
        frame: &mut Frame<'_>,
        depth: usize,
    ) -> Step<()> {
        match target {
            Expr::Name(name) => {
                frame.names.insert(name.id.to_string(), value);
                Ok(())
            }
            Expr::Tuple(targets) => {
                let Item::Plain(Value::List(items) | Value::Tuple(items)) = value else {
                    return Err(Stop::Unread);
                };
                if items.len() != targets.elts.len() {
                    return Err(Stop::Unread);
                }
                for (target, item) in targets.elts.iter().zip(items) {
                    self.store(target, Item::Plain(item), frame, depth)?;
                }
                Ok(())
            }
            Expr::Attribute(attribute) => {
                let Item::Instance(place) = self.evaluate(&attribute.value, frame, depth)? else {
                    return Err(Stop::Unread);
                };
                let name = attribute.attr.as_str();
                let class = read(self.class_of(place))?;
                // Assigning a property raises, and a method name hides it.
                if name.starts_with("__")
                    || self.program.outside_writes.contains(name)
                    || class.properties.contains_key(name)
                    || class.methods.contains_key(name)
                {
                    return Err(Stop::Unread);
                }
                let instance = read(self.instances.get_mut(place))?;
                instance.fields.insert(name.to_string(), value);
                Ok(())
            }
            _ => Err(Stop::Unread),
        }
    }

    fn class_of(&self, place: usize) -> Option<&'a Class> {
        let program = self.program;
        program.classes.get(&self.instances.get(place)?.class)
    }

    fn truth(&mut self, expr: &Expr, frame: &mut Frame<'_>, depth: usize) -> Step<bool> {
        let item = self.evaluate(expr, frame, depth)?;
        read(truthy(&item))
    }

    /// Whether what a test asserts holds. A check that names no value
    /// (`assert is_priority(amount)`) is weak by design, whatever this run
    /// sees: where it fails or raises, the older rules decide.
    fn asserted(&mut self, expr: &Expr, frame: &mut Frame<'_>, depth: usize) -> Step<bool> {
        match self.truth(expr, frame, depth) {
            Ok(true) => Ok(true),
            decided if names_a_value(expr) => decided,
            _ => Err(Stop::Unread),
        }
    }

    fn iterate(&mut self, expr: &Expr, frame: &mut Frame<'_>, depth: usize) -> Step<Vec<Item>> {
        let items = match self.evaluate(expr, frame, depth)? {
            Item::Plain(Value::List(items) | Value::Tuple(items)) | Item::Range(items) => items,
            Item::Plain(Value::Str(text)) => text
                .chars()
                .map(|letter| Value::Str(letter.to_string()))
                .collect(),
            _ => return Err(Stop::Unread),
        };
        Ok(items.into_iter().map(Item::Plain).collect())
    }

    fn evaluate(&mut self, expr: &Expr, frame: &mut Frame<'_>, depth: usize) -> Step<Item> {
        self.tick()?;
        match expr {
            Expr::Constant(_) => read(literal(expr)).map(Item::Plain),
            Expr::Name(name) => self.name(name.id.as_str(), frame),
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                let mut items = Vec::new();
                for element in elts {
                    items.push(self.plain(element, frame, depth)?);
                }
                Ok(Item::Plain(if matches!(expr, Expr::List(_)) {
                    Value::List(items)
                } else {
                    Value::Tuple(items)
                }))
            }
            Expr::JoinedStr(joined) => {
                let mut out = String::new();
                for part in &joined.values {
                    match part {
                        Expr::Constant(constant) => match &constant.value {
                            ast::Constant::Str(text) => out.push_str(text),
                            _ => return Err(Stop::Unread),
                        },
                        Expr::FormattedValue(formatted)
                            if formatted.conversion == ast::ConversionFlag::None
                                && formatted.format_spec.is_none() =>
                        {
                            let value = self.plain(&formatted.value, frame, depth)?;
                            out.push_str(&read(value.display())?);
                        }
                        _ => return Err(Stop::Unread),
                    }
                }
                bounded(Value::Str(out))
            }
            Expr::UnaryOp(unary) => {
                let operand = self.evaluate(&unary.operand, frame, depth)?;
                match (unary.op, &operand) {
                    (ast::UnaryOp::Not, _) => {
                        Ok(Item::Plain(Value::Bool(!read(truthy(&operand))?)))
                    }
                    (ast::UnaryOp::USub, Item::Plain(value)) => read(match value.number() {
                        Some(Number::Int(value)) => value.checked_neg().map(Value::Int),
                        Some(Number::Float(value)) => Some(Value::Float(-value)),
                        None => None,
                    })
                    .map(Item::Plain),
                    _ => Err(Stop::Unread),
                }
            }
            Expr::BinOp(operation) => {
                let left = self.evaluate(&operation.left, frame, depth)?;
                let right = self.evaluate(&operation.right, frame, depth)?;
                binary(&operation.op, &left, &right)
            }
            Expr::BoolOp(operation) => {
                let mut last = Err(Stop::Unread);
                for operand in &operation.values {
                    let item = self.evaluate(operand, frame, depth)?;
                    let truth = read(truthy(&item))?;
                    last = Ok(item);
                    if truth == (operation.op == ast::BoolOp::Or) {
                        break;
                    }
                }
                last
            }
            Expr::IfExp(choice) => {
                if self.truth(&choice.test, frame, depth)? {
                    self.evaluate(&choice.body, frame, depth)
                } else {
                    self.evaluate(&choice.orelse, frame, depth)
                }
            }
            Expr::Compare(compare) => {
                let mut left = self.evaluate(&compare.left, frame, depth)?;
                for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                    let right = self.evaluate(right, frame, depth)?;
                    if !read(compares(op, &left, &right))? {
                        return Ok(Item::Plain(Value::Bool(false)));
                    }
                    left = right;
                }
                Ok(Item::Plain(Value::Bool(true)))
            }
            Expr::Attribute(attribute) => {
                let Item::Instance(place) = self.evaluate(&attribute.value, frame, depth)? else {
                    return Err(Stop::Unread);
                };
                let name = attribute.attr.as_str();
                self.visited.insert(name.to_string());
                let class = read(self.class_of(place))?;
                if let Some(getter) = class.properties.get(name) {
                    return self.call(getter, vec![(None, Item::Instance(place))], depth);
                }
                read(
                    self.instances
                        .get(place)
                        .and_then(|instance| instance.fields.get(name))
                        .cloned(),
                )
            }
            Expr::Subscript(subscript) => {
                let base = self.plain(&subscript.value, frame, depth)?;
                if let Expr::Slice(slice) = subscript.slice.as_ref() {
                    let mut bounds = [None; 3];
                    for (bound, given) in
                        bounds
                            .iter_mut()
                            .zip([&slice.lower, &slice.upper, &slice.step])
                    {
                        if let Some(given) = given {
                            match self.plain(given, frame, depth)? {
                                Value::Int(value) => *bound = Some(value),
                                Value::None => {}
                                _ => return Err(Stop::Unread),
                            }
                        }
                    }
                    let [lower, upper, step] = bounds;
                    return read(builtins::slice(base, lower, upper, step)).map(Item::Plain);
                }
                let index = self.plain(&subscript.slice, frame, depth)?;
                element(&base, &index)
            }
            Expr::Call(call) => self.call_expression(call, frame, depth),
            _ => read(literal(expr)).map(Item::Plain),
        }
    }

    /// The value of `expr`, which is no object or `range`.
    fn plain(&mut self, expr: &Expr, frame: &mut Frame<'_>, depth: usize) -> Step<Value> {
        match self.evaluate(expr, frame, depth)? {
            Item::Plain(value) => Ok(value),
            _ => Err(Stop::Unread),
        }
    }

    fn name(&mut self, name: &str, frame: &Frame<'_>) -> Step<Item> {
        if let Some(item) = frame.names.get(name) {
            return Ok(item.clone());
        }
        if frame.bound.contains(name) {
            return Err(Stop::Unread);
        }
        let target = if frame.test {
            read(self.test.spellings.get(name))?.as_str()
        } else {
            name
        };
        let item = read(self.program.constants.get(target).cloned())?;
        self.visited.insert(target.to_string());
        Ok(item)
    }

    fn call_expression(
        &mut self,
        call: &ast::ExprCall,
        frame: &mut Frame<'_>,
        depth: usize,
    ) -> Step<Item> {
        // Python evaluates the callee before the arguments.
        enum Callee<'c> {
            Function(&'c Function),
            Helper(&'c TestHelper, usize),
            Method(&'c Function, usize),
            Class(&'c str, &'c Class),
            Value(Value, &'c str),
            Builtin(&'c str),
            Check(&'c str),
        }
        let program = self.program;
        let callee = match call.func.as_ref() {
            Expr::Name(name) => {
                let name = name.id.as_str();
                if frame.names.contains_key(name) || frame.bound.contains(name) {
                    return Err(Stop::Unread);
                }
                let target = if frame.test {
                    self.test.spellings.get(name).map(String::as_str)
                } else {
                    Some(name)
                };
                self.visited.insert(target.unwrap_or(name).to_string());
                if let Some(function) = target.and_then(|name| program.functions.get(name)) {
                    Callee::Function(function)
                } else if let Some((place, helper)) = self
                    .helper(name, false)
                    .filter(|_| frame.test && target.is_none())
                {
                    Callee::Helper(helper, place)
                } else if let Some((name, class)) =
                    target.and_then(|name| program.classes.get_key_value(name))
                {
                    Callee::Class(name, class)
                } else if BUILTINS.contains(&name)
                    && if frame.test {
                        target.is_none() && (self.test.builtin)(name)
                    } else {
                        program.names.unbound(name)
                    }
                {
                    Callee::Builtin(name)
                } else {
                    return Err(Stop::Unread);
                }
            }
            Expr::Attribute(attribute) => {
                let method = attribute.attr.as_str();
                match self.evaluate(&attribute.value, frame, depth)? {
                    Item::Instance(place) => {
                        self.visited.insert(method.to_string());
                        let stored = self
                            .instances
                            .get(place)
                            .is_none_or(|instance| instance.fields.contains_key(method));
                        let class = read(self.class_of(place).filter(|_| !stored))?;
                        Callee::Method(read(class.methods.get(method))?, place)
                    }
                    Item::Plain(value) => Callee::Value(value, method),
                    Item::TestCase => {
                        self.visited.insert(method.to_string());
                        match self.helper(method, true) {
                            Some((place, helper)) => Callee::Helper(helper, place),
                            None if self.test.unittest => Callee::Check(method),
                            None => return Err(Stop::Unread),
                        }
                    }
                    Item::Range(_) => return Err(Stop::Unread),
                }
            }
            _ => return Err(Stop::Unread),
        };
        // `isinstance` names classes, which are not values here.
        if let Callee::Builtin("isinstance") = callee {
            let ([value, classes], []) = (call.args.as_slice(), call.keywords.as_slice()) else {
                return Err(Stop::Unread);
            };
            let value = self.evaluate(value, frame, depth)?;
            return self.is_instance(&value, classes, frame);
        }
        let place = (frame.helper, call.range);
        if let Callee::Check(_) = callee {
            self.current = Some(place);
        }
        let weak_check = matches!(callee, Callee::Check("assertTrue" | "assertFalse"))
            && !call.args.iter().all(names_a_value);
        let mut arguments = Vec::new();
        for argument in &call.args {
            if let Expr::Starred(starred) = argument {
                let items = self.iterate(&starred.value, frame, depth)?;
                arguments.extend(items.into_iter().map(|item| (None, item)));
                continue;
            }
            let value = match self.evaluate(argument, frame, depth) {
                Err(_) if weak_check => return Err(Stop::Unread),
                value => value?,
            };
            arguments.push((None, value));
        }
        for keyword in &call.keywords {
            let name = read(keyword.arg.as_deref())?;
            arguments.push((
                Some(name.to_string()),
                self.evaluate(&keyword.value, frame, depth)?,
            ));
        }
        match callee {
            Callee::Function(function) => self.call(function, arguments, depth),
            Callee::Helper(helper, place) => {
                if helper.method {
                    arguments.insert(0, (None, Item::TestCase));
                }
                self.call_in(&helper.function, arguments, depth, Some(place))
            }
            Callee::Method(function, place) => {
                arguments.insert(0, (None, Item::Instance(place)));
                self.call(function, arguments, depth)
            }
            Callee::Class(name, class) => {
                let place = self.instances.len();
                self.instances.push(Instance {
                    class: name.to_string(),
                    fields: BTreeMap::new(),
                });
                match class.methods.get("__init__") {
                    Some(init) => {
                        arguments.insert(0, (None, Item::Instance(place)));
                        // `__init__` may only return `None`.
                        match self.call(init, arguments, depth)? {
                            Item::Plain(Value::None) => {}
                            _ => return Err(Stop::Unread),
                        }
                    }
                    None if arguments.is_empty() => {}
                    None => return Err(Stop::Unread),
                }
                Ok(Item::Instance(place))
            }
            Callee::Value(value, method) => {
                let arguments = positional(arguments)?
                    .into_iter()
                    .map(|item| match item {
                        Item::Plain(value) => Ok(value),
                        _ => Err(Stop::Unread),
                    })
                    .collect::<Step<Vec<_>>>()?;
                bounded(read(builtins::method(&value, method, &arguments))?)
            }
            Callee::Builtin(name) => builtin(name, positional(arguments)?),
            Callee::Check(name) => {
                if !read(unittest_holds(name, &positional(arguments)?))? {
                    if weak_check {
                        return Err(Stop::Unread);
                    }
                    self.current = Some(place);
                    return raised("AssertionError");
                }
                self.current = None;
                self.checks.push(place);
                Ok(Item::Plain(Value::None))
            }
        }
    }

    /// The helper of the test's file that `name` calls.
    fn helper(&self, name: &str, method: bool) -> Option<(usize, &'a TestHelper)> {
        let test = self.test;
        test.helpers
            .iter()
            .enumerate()
            .find(|(_, helper)| helper.method == method && helper.name == name)
    }

    fn call(
        &mut self,
        function: &Function,
        arguments: Vec<(Option<String>, Item)>,
        depth: usize,
    ) -> Step<Item> {
        self.call_in(function, arguments, depth, None)
    }

    /// Runs `function` of the changed module, or the test file's `helper`.
    fn call_in(
        &mut self,
        function: &Function,
        arguments: Vec<(Option<String>, Item)>,
        depth: usize,
        helper: Option<usize>,
    ) -> Step<Item> {
        if depth >= MAX_DEPTH {
            return Err(Stop::Unread);
        }
        let mut names = BTreeMap::new();
        for (index, (keyword, item)) in arguments.into_iter().enumerate() {
            let name = match keyword {
                Some(name) => function
                    .parameters
                    .iter()
                    .find(|(parameter, _)| *parameter == name)
                    .map(|(parameter, _)| parameter),
                None => function
                    .parameters
                    .get(index)
                    .map(|(parameter, _)| parameter),
            };
            if names.insert(read(name)?.clone(), item).is_some() {
                return Err(Stop::Unread);
            }
        }
        for (parameter, default) in &function.parameters {
            if !names.contains_key(parameter) {
                let default = read(default.as_ref().and_then(literal))?;
                names.insert(parameter.clone(), Item::Plain(default));
            }
        }
        let mut frame = Frame {
            names,
            bound: &function.bound,
            test: helper.is_some(),
            helper,
        };
        match self.block(&function.body, &mut frame, depth + 1)? {
            Flow::Return(item) => Ok(item),
            Flow::Next => Ok(Item::Plain(Value::None)),
            Flow::Break | Flow::Continue => Err(Stop::Unread),
        }
    }

    fn is_instance(&mut self, value: &Item, classes: &Expr, frame: &Frame<'_>) -> Step<Item> {
        let classes: &[Expr] = match classes {
            Expr::Tuple(tuple) => &tuple.elts,
            class => std::slice::from_ref(class),
        };
        let mut found = false;
        for class in classes {
            let Expr::Name(name) = class else {
                return Err(Stop::Unread);
            };
            let name = name.id.as_str();
            let builtin = if frame.test {
                (self.test.builtin)(name)
            } else {
                self.program.names.unbound(name)
            };
            if !builtin || frame.names.contains_key(name) || frame.bound.contains(name) {
                return Err(Stop::Unread);
            }
            self.visited.insert(name.to_string());
            let holds =
                |scalar: fn(&Value) -> bool| matches!(value, Item::Plain(value) if scalar(value));
            found |= match name {
                "int" => holds(|value| matches!(value, Value::Int(_) | Value::Bool(_))),
                "bool" => holds(|value| matches!(value, Value::Bool(_))),
                "str" => holds(|value| matches!(value, Value::Str(_))),
                "float" => holds(|value| matches!(value, Value::Float(_))),
                "list" => holds(|value| matches!(value, Value::List(_))),
                "tuple" => holds(|value| matches!(value, Value::Tuple(_))),
                "dict" => holds(|value| matches!(value, Value::Dict(_))),
                _ => return Err(Stop::Unread),
            };
        }
        Ok(Item::Plain(Value::Bool(found)))
    }
}

fn positional(arguments: Vec<(Option<String>, Item)>) -> Step<Vec<Item>> {
    arguments
        .into_iter()
        .map(|(keyword, item)| match keyword {
            None => Ok(item),
            Some(_) => Err(Stop::Unread),
        })
        .collect()
}

/// Whether a `unittest.TestCase` assertion method accepts its arguments.
fn unittest_holds(name: &str, arguments: &[Item]) -> Option<bool> {
    use ast::CmpOp;
    let none = Item::Plain(Value::None);
    match (name, arguments) {
        ("assertTrue", [value]) => truthy(value),
        ("assertFalse", [value]) => truthy(value).map(|truth| !truth),
        ("assertIsNone", [value]) => compares(&CmpOp::Is, value, &none),
        ("assertIsNotNone", [value]) => compares(&CmpOp::IsNot, value, &none),
        (_, [left, right]) => {
            let op = match name {
                "assertEqual" => CmpOp::Eq,
                "assertNotEqual" => CmpOp::NotEq,
                "assertIs" => CmpOp::Is,
                "assertIsNot" => CmpOp::IsNot,
                "assertIn" => CmpOp::In,
                "assertNotIn" => CmpOp::NotIn,
                "assertGreater" => CmpOp::Gt,
                "assertGreaterEqual" => CmpOp::GtE,
                "assertLess" => CmpOp::Lt,
                "assertLessEqual" => CmpOp::LtE,
                _ => return None,
            };
            compares(&op, left, right)
        }
        _ => None,
    }
}

/// `str(item)`.
fn display(item: &Item) -> Option<String> {
    match item {
        Item::Plain(value) => value.display(),
        _ => None,
    }
}

/// A value no longer than a run may build.
fn bounded(value: Value) -> Step<Item> {
    let length = match &value {
        Value::Str(text) => text.len(),
        Value::List(items) | Value::Tuple(items) => items.len(),
        _ => 0,
    };
    read((length <= MAX_LENGTH).then_some(Item::Plain(value)))
}

/// Whether an asserted expression compares with a value, in every operand.
fn names_a_value(expr: &Expr) -> bool {
    match expr {
        Expr::Compare(_) => true,
        Expr::UnaryOp(not) => matches!(not.op, ast::UnaryOp::Not) && names_a_value(&not.operand),
        Expr::BoolOp(all) => all.values.iter().all(names_a_value),
        _ => false,
    }
}

fn truthy(item: &Item) -> Option<bool> {
    match item {
        Item::Plain(value) => Some(value.truth()),
        _ => None,
    }
}

fn binary(op: &ast::Operator, left: &Item, right: &Item) -> Step<Item> {
    let (Item::Plain(left), Item::Plain(right)) = (left, right) else {
        return Err(Stop::Unread);
    };
    let divides = matches!(
        op,
        ast::Operator::Div | ast::Operator::FloorDiv | ast::Operator::Mod
    );
    let zero = match right.number() {
        Some(Number::Int(value)) => value == 0,
        Some(Number::Float(value)) => value == 0.0,
        None => false,
    };
    if divides && zero && left.number().is_some() {
        return raised("ZeroDivisionError");
    }
    bounded(read(builtins::arithmetic(op, left.clone(), right.clone()))?)
}

fn compares(op: &ast::CmpOp, left: &Item, right: &Item) -> Option<bool> {
    match (left, right) {
        (Item::Plain(left), Item::Plain(right)) => builtins::compare(op, left, right),
        _ => None,
    }
}

/// `base[index]`.
fn element(base: &Value, index: &Value) -> Step<Item> {
    if let Some(value) = builtins::item(base, index) {
        return Ok(Item::Plain(value));
    }
    match (base, index) {
        (Value::Str(_) | Value::List(_) | Value::Tuple(_), Value::Int(_)) => raised("IndexError"),
        (Value::Dict(entries), key) if matches!(entry(entries, key), Some(None)) => {
            raised("KeyError")
        }
        _ => Err(Stop::Unread),
    }
}

fn builtin(name: &str, arguments: Vec<Item>) -> Step<Item> {
    if name == "range" {
        return range(&arguments);
    }
    // Printing a plain value changes nothing a check can read.
    if name == "print" && arguments.iter().all(|item| matches!(item, Item::Plain(_))) {
        return Ok(Item::Plain(Value::None));
    }
    // These only iterate, so a `range` does what a list of its numbers does.
    let iterates = matches!(
        name,
        "any" | "all" | "list" | "tuple" | "sum" | "min" | "max" | "sorted"
    );
    let values = arguments
        .into_iter()
        .map(|item| match item {
            Item::Plain(value) => Ok(value),
            Item::Range(items) if iterates => Ok(Value::List(items)),
            _ => Err(Stop::Unread),
        })
        .collect::<Step<Vec<_>>>()?;
    if let ("min" | "max", [Value::List(items) | Value::Tuple(items)]) = (name, values.as_slice())
        && items.is_empty()
    {
        return raised("ValueError");
    }
    bounded(read(builtins::function(name, &values))?)
}

fn range(arguments: &[Item]) -> Step<Item> {
    let bounds: Vec<i128> = read(
        arguments
            .iter()
            .map(|item| match item {
                Item::Plain(Value::Int(value)) => Some(*value),
                _ => None,
            })
            .collect::<Option<_>>(),
    )?;
    let (from, to) = match bounds.as_slice() {
        [to] => (0, *to),
        [from, to] => (*from, *to),
        _ => return Err(Stop::Unread),
    };
    let length = to.saturating_sub(from).max(0);
    read((length <= MAX_LENGTH as i128).then_some(()))?;
    Ok(Item::Range(
        (from..from.saturating_add(length))
            .map(Value::Int)
            .collect(),
    ))
}

/// `re.search(pattern, text)` for a pattern of plain characters, escaped
/// punctuation and `.`; `None` for any other pattern.
fn plain_search(pattern: &str, text: &str) -> Option<bool> {
    let mut wanted = Vec::new();
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        wanted.push(match ch {
            '\\' => Some(chars.next().filter(char::is_ascii_punctuation)?),
            '.' => None,
            '^' | '$' | '*' | '+' | '?' | '{' | '}' | '[' | ']' | '|' | '(' | ')' => return None,
            ch => Some(ch),
        });
    }
    let text: Vec<char> = text.chars().collect();
    if wanted.is_empty() {
        return Some(true);
    }
    Some(text.windows(wanted.len()).any(|window| {
        window
            .iter()
            .zip(&wanted)
            .all(|(ch, wanted)| wanted.map_or(*ch != '\n', |wanted| wanted == *ch))
    }))
}
