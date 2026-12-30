//! Whether one call of an owner can raise anywhere but at its `raise` and
//! `assert` statements (#17436).
//!
//! A helper, `int(text)`, `table[key]` or an unpacking raises a text no
//! statement of the module spells, so a container with a second member counts
//! only for a call that runs none of them. The owner's body is followed from
//! its first statement, taking the one arm of an `if` when the call's literal
//! arguments decide it. A form not listed here counts as one that can raise.
//!
//! Two calls are read through:
//!
//! - anything in the body of the `try` whose handler holds the changed raise,
//!   when that handler takes every class the test expects;
//! - a method called with no arguments on `None`, or a plain read or text
//!   method on another value built from literals, when that handler exists and
//!   the test expects no class an `AttributeError` is. A read of a literal
//!   stream needs neither.
//!
//! A name counts as one that can raise unless every path so far bound it, one
//! top-level statement of the module binds it, or it is a builtin.
//!
//! Not read: an operator (`==`, `<`, truth) that an argument's own class
//! defines and that raises.

use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::call_failure;
use crate::analysis::language::python::exception_variant::builtin_exception_parent;
use crate::analysis::language::python::module_constants::{
    ModuleBindingFacts, function_bound_names, visit_statements,
};
use crate::analysis::language::python::source_utils::{
    SourceText, line_for_range_end, line_for_range_start,
};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

/// The owner's definition and where its changed raise is.
pub(super) struct OwnerRun {
    function: ast::StmtFunctionDef,
    raise_range: (usize, usize),
    is_method: bool,
    bindings: ModuleBindingFacts,
    /// Every name the owner's own scope binds, parameters included.
    local_names: Vec<String>,
    /// Names one top-level statement of the module binds.
    module_names: BTreeSet<String>,
    /// Those of them an import or a `class` binds.
    module_classes: BTreeSet<String>,
}

/// What is known of a value the owner's body reads.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Int(i64),
    Text(String),
    Nothing,
    /// `io.StringIO` or `io.BytesIO` over a literal.
    Stream,
    /// Built from literals, with a value not followed.
    Builtin,
    /// The exception an `except ... as` clause binds.
    Caught,
    Unknown,
}

type Locals = BTreeMap<String, Value>;

/// The methods a statement may call without arguments on a value built from
/// literals, because an `AttributeError` is all they raise that matters.
type Methods = &'static [&'static str];

const NONE_CAUGHT: Methods = &[];
const READS: Methods = &["read", "readline", "readlines", "getvalue"];
const TEXT: Methods = &["strip", "lstrip", "rstrip", "lower", "upper", "split"];
/// `TEXT` and the two that may also raise a `UnicodeError`.
const TEXT_AND_CODEC: Methods = &[
    "strip", "lstrip", "rstrip", "lower", "upper", "split", "encode", "decode",
];

/// How control leaves a run of statements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    /// Something other than a `raise` or `assert` may raise.
    MayRaise,
    Continues,
    Ends,
}

impl OwnerRun {
    pub(super) fn read(
        owner: &PythonOwner,
        source: &str,
        body: &[Stmt],
        bindings: ModuleBindingFacts,
        raise_line: usize,
    ) -> Option<Self> {
        let text = SourceText::new(source);
        let is_owner = |function: &&ast::StmtFunctionDef| {
            function.name.as_str() == owner.name
                && line_for_range_start(&text, function.range) == owner.start_line
        };
        let (function, scope) = body.iter().find_map(|stmt| {
            let scope = match stmt {
                // A second definition of the class may be the one called.
                Stmt::ClassDef(class) if bindings.bound_once(class.name.as_str()) => {
                    class.body.as_slice()
                }
                _ => std::slice::from_ref(stmt),
            };
            let function = scope.iter().find_map(|stmt| match stmt {
                Stmt::FunctionDef(function) if is_owner(&function) => Some(function),
                _ => None,
            })?;
            Some((function, scope))
        })?;
        // A decorator may run anything around the call, and so may what a
        // later binding of the name holds.
        let is_method = !owner.class_path.is_empty();
        let defined_once = if is_method {
            scope
                .iter()
                .filter(|stmt| matches!(stmt, Stmt::FunctionDef(function) if function.name.as_str() == owner.name))
                .count()
                == 1
        } else {
            bindings.bound_once(&owner.name)
        };
        if !function.decorator_list.is_empty() || !defined_once || bindings.assigns_dunder() {
            return None;
        }
        let mut raise_range = None;
        visit_statements(&function.body, &mut |stmt| {
            if let Stmt::Raise(raise) = stmt
                && line_for_range_start(&text, raise.range) <= raise_line
                && raise_line <= line_for_range_end(&text, raise.range)
            {
                raise_range = Some(offsets(raise.range()));
            }
        });
        let (start, end) = offsets(function.range);
        let written = source.get(start..end)?;
        // A walrus may rebind a name inside any expression.
        if written.contains(":=") {
            return None;
        }
        let local_names = function_bound_names(&function.args, &function.body, written)?;
        let (module_names, module_classes) = top_level_names(body);
        Some(Self {
            function: function.clone(),
            raise_range: raise_range?,
            is_method,
            bindings,
            local_names,
            module_names,
            module_classes,
        })
    }

    /// Whether `name` in the owner's body is the builtin.
    fn is_builtin(&self, name: &str) -> bool {
        !self.local_names.iter().any(|local| local == name) && self.bindings.unbound(name)
    }

    /// Whether reading `name`, which no path so far bound, finds a value.
    fn is_bound_outside(&self, name: &str) -> bool {
        // Not on every platform or in every process.
        let always_there = name == "__name__" || !name.starts_with('_') && name != "WindowsError";
        if self.is_builtin(name) {
            return always_there && call_failure::builtin(name);
        }
        self.is_module_name(name, &self.module_names)
    }

    fn is_module_name(&self, name: &str, names: &BTreeSet<String>) -> bool {
        !self.local_names.iter().any(|local| local == name)
            && self.bindings.bound_once(name)
            && names.contains(name)
    }

    /// Whether `call`, under a test that expects one of `expected`, raises
    /// only at a `raise` or `assert` statement.
    pub(super) fn raises_only_by_statement(
        &self,
        call: &ast::ExprCall,
        expected: &[String],
    ) -> bool {
        self.bind(call).is_some_and(|mut locals| {
            self.block(&self.function.body, &mut locals, expected, NONE_CAUGHT) != Flow::MayRaise
        })
    }

    /// The parameters' values for `call`, or `None` when the call does not fit
    /// the signature.
    fn bind(&self, call: &ast::ExprCall) -> Option<Locals> {
        let args = &self.function.args;
        if args.vararg.is_some() || args.kwarg.is_some() {
            return None;
        }
        let mut locals = Locals::new();
        let mut positional = args.posonlyargs.iter().chain(&args.args);
        if self.is_method {
            locals.insert(positional.next()?.def.arg.to_string(), Value::Unknown);
        }
        for argument in &call.args {
            locals.insert(positional.next()?.def.arg.to_string(), literal(argument));
        }
        for keyword in &call.keywords {
            let name = keyword.arg.as_ref()?.to_string();
            let positional_only = |parameter: &ast::ArgWithDefault| parameter.def.arg == *name;
            if args.posonlyargs.iter().any(positional_only) {
                return None;
            }
            if locals.insert(name, literal(&keyword.value)).is_some() {
                return None;
            }
        }
        let parameters: Vec<_> = args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .collect();
        for parameter in &parameters {
            let name = parameter.def.arg.to_string();
            if let Entry::Vacant(unset) = locals.entry(name) {
                let default = match parameter.default.as_deref()? {
                    Expr::Call(_) => Value::Unknown,
                    default => literal(default),
                };
                unset.insert(default);
            }
        }
        (locals.len() == parameters.len()).then_some(locals)
    }

    fn block(
        &self,
        body: &[Stmt],
        locals: &mut Locals,
        expected: &[String],
        caught: Methods,
    ) -> Flow {
        for stmt in body {
            match self.statement(stmt, locals, expected, caught) {
                Flow::Continues => {}
                flow => return flow,
            }
        }
        Flow::Continues
    }

    /// `caught` lists methods only in the body of the `try` whose handler holds
    /// the raise, under a test an `AttributeError` does not pass.
    fn statement(
        &self,
        stmt: &Stmt,
        locals: &mut Locals,
        expected: &[String],
        caught: Methods,
    ) -> Flow {
        let quiet =
            |value: &Expr, locals: &Locals, flow: Flow| match self.value(value, locals, caught) {
                Some(_) => flow,
                None => Flow::MayRaise,
            };
        match stmt {
            Stmt::Pass(_) | Stmt::Global(_) | Stmt::Nonlocal(_) => Flow::Continues,
            // Its text is read with the module's other raises.
            Stmt::Raise(raise) => match raise.cause.as_deref() {
                None => Flow::Ends,
                // Any other cause may not be an exception.
                Some(cause) => match self.value(cause, locals, caught) {
                    Some(Value::Nothing | Value::Caught) => Flow::Ends,
                    _ => Flow::MayRaise,
                },
            },
            Stmt::Assert(assert) => quiet(&assert.test, locals, Flow::Continues),
            Stmt::Expr(statement) => quiet(&statement.value, locals, Flow::Continues),
            Stmt::Return(statement) => match &statement.value {
                Some(value) => quiet(value, locals, Flow::Ends),
                None => Flow::Ends,
            },
            Stmt::Assign(assign) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return Flow::MayRaise;
                };
                match self.value(&assign.value, locals, caught) {
                    Some(value) => {
                        locals.insert(target.id.to_string(), value);
                        Flow::Continues
                    }
                    None => Flow::MayRaise,
                }
            }
            Stmt::If(branch) => {
                if self.value(&branch.test, locals, caught).is_none() {
                    return Flow::MayRaise;
                }
                match self.truth(&branch.test, locals) {
                    Some(true) => self.block(&branch.body, locals, expected, caught),
                    Some(false) => self.block(&branch.orelse, locals, expected, caught),
                    None => self.arms(&[&branch.body, &branch.orelse], locals, expected, caught),
                }
            }
            Stmt::Try(statement) => self.try_statement(statement, locals, expected),
            _ => Flow::MayRaise,
        }
    }

    /// Runs each arm from the same values and keeps what every arm that goes
    /// on agrees on.
    fn arms(
        &self,
        arms: &[&[Stmt]],
        locals: &mut Locals,
        expected: &[String],
        caught: Methods,
    ) -> Flow {
        let mut after = Vec::new();
        for arm in arms {
            let mut values = locals.clone();
            match self.block(arm, &mut values, expected, caught) {
                Flow::MayRaise => return Flow::MayRaise,
                Flow::Continues => after.push(values),
                Flow::Ends => {}
            }
        }
        join(after, locals)
    }

    fn try_statement(
        &self,
        statement: &ast::StmtTry,
        locals: &mut Locals,
        expected: &[String],
    ) -> Flow {
        let holds_raise = |handler: &ast::ExceptHandler| {
            let (start, end) = offsets(handler.range());
            start <= self.raise_range.0 && self.raise_range.1 <= end
        };
        if !statement
            .handlers
            .iter()
            .all(|handler| self.names_classes(handler))
        {
            return Flow::MayRaise;
        }
        let handler = statement
            .handlers
            .iter()
            .find(|handler| holds_raise(handler));
        let covered = handler.is_some_and(|handler| self.takes_every(handler, expected));
        // The body may stop at any of its statements.
        let interrupted = |body: &[Stmt], locals: &Locals| {
            let mut locals = locals.clone();
            for name in assigned_names(body) {
                if let Some(value) = locals.get_mut(&name) {
                    *value = Value::Unknown;
                }
            }
            locals
        };
        let mut stopped = interrupted(&statement.body, locals);
        let mut done = locals.clone();
        let mut flow = Flow::Continues;
        if covered {
            // Whatever the body raises for this test reaches the handler. It
            // may close a stream.
            for value in stopped.values_mut().chain(done.values_mut()) {
                if *value == Value::Stream {
                    *value = Value::Unknown;
                }
            }
            for name in assigned_names(&statement.body) {
                done.insert(name, Value::Unknown);
            }
            for stmt in &statement.body {
                match stmt {
                    Stmt::Assign(_) | Stmt::Expr(_) | Stmt::Pass(_) => {}
                    Stmt::Return(_) => flow = Flow::Ends,
                    // A form that binds otherwise is not followed.
                    _ => return Flow::MayRaise,
                }
            }
        } else {
            let passes_on = |raised: &str| {
                expected.is_empty() || expected.iter().any(|class| takes(class, raised))
            };
            let caught = if handler.is_none() || passes_on("AttributeError") {
                NONE_CAUGHT
            } else if passes_on("UnicodeEncodeError") || passes_on("UnicodeDecodeError") {
                TEXT
            } else {
                TEXT_AND_CODEC
            };
            flow = self.block(&statement.body, &mut done, expected, caught);
        }
        if flow == Flow::Continues {
            flow = self.block(&statement.orelse, &mut done, expected, NONE_CAUGHT);
        }
        let mut after = Vec::new();
        match flow {
            Flow::MayRaise => return Flow::MayRaise,
            Flow::Continues => after.push(done),
            Flow::Ends => {}
        }
        let mut last = interrupted(&statement.orelse, &stopped);
        for ast::ExceptHandler::ExceptHandler(handler) in &statement.handlers {
            let mut values = stopped.clone();
            if let Some(name) = &handler.name {
                values.insert(name.to_string(), Value::Caught);
            }
            let flow = self.block(&handler.body, &mut values, expected, NONE_CAUGHT);
            last = interrupted(&handler.body, &last);
            // Leaving the handler unbinds its name.
            if let Some(name) = &handler.name {
                values.remove(name.as_str());
                last.remove(name.as_str());
            }
            match flow {
                Flow::MayRaise => return Flow::MayRaise,
                Flow::Continues => after.push(values),
                Flow::Ends => {}
            }
        }
        let finally = self.block(&statement.finalbody, &mut last, expected, NONE_CAUGHT);
        if finally != Flow::Continues {
            return finally;
        }
        let flow = join(after, locals);
        for name in assigned_names(&statement.finalbody) {
            // `last` holds the name when every path through `finally` binds it.
            if last.contains_key(&name) || locals.contains_key(&name) {
                locals.insert(name, Value::Unknown);
            }
        }
        flow
    }

    /// Whether matching an exception against the clause cannot itself raise.
    fn names_classes(&self, handler: &ast::ExceptHandler) -> bool {
        let ast::ExceptHandler::ExceptHandler(clause) = handler;
        let is_class = |expr: &Expr| match expr {
            Expr::Name(name) => {
                let name = name.id.as_str();
                self.is_module_name(name, &self.module_classes)
                    || self.is_builtin(name)
                        && (name == "BaseException" || builtin_exception_parent(name).is_some())
            }
            Expr::Attribute(attribute) => {
                matches!(attribute.value.as_ref(), Expr::Name(module)
                    if self.is_module_name(module.id.as_str(), &self.module_classes))
            }
            _ => false,
        };
        match clause.type_.as_deref() {
            None => true,
            Some(Expr::Tuple(tuple)) => tuple.elts.iter().all(is_class),
            Some(class) => is_class(class),
        }
    }

    fn takes_every(&self, handler: &ast::ExceptHandler, expected: &[String]) -> bool {
        let ast::ExceptHandler::ExceptHandler(clause) = handler;
        if clause.type_.is_none() {
            return true;
        }
        let mut taken = handler_classes(handler);
        taken.retain(|name| self.is_builtin(name));
        !expected.is_empty()
            && expected.iter().all(|class| {
                let mut class = Some(class.as_str());
                while let Some(name) = class {
                    if taken.iter().any(|taken| taken == name) {
                        return true;
                    }
                    class = builtin_exception_parent(name);
                }
                false
            })
    }

    /// The value of an expression that cannot raise, or `None`.
    fn value(&self, expr: &Expr, locals: &Locals, caught: Methods) -> Option<Value> {
        let quiet = |expr: &Expr| self.value(expr, locals, caught).is_some();
        match expr {
            Expr::Constant(_) => Some(literal(expr)),
            Expr::UnaryOp(unary) => match unary.op {
                ast::UnaryOp::Not => quiet(&unary.operand).then_some(Value::Builtin),
                _ => is_signed_number(unary).then(|| literal(expr)),
            },
            Expr::Name(name) => match locals.get(name.id.as_str()) {
                Some(value) => Some(value.clone()),
                None => self
                    .is_bound_outside(name.id.as_str())
                    .then_some(Value::Unknown),
            },
            Expr::BoolOp(operation) => operation.values.iter().all(quiet).then_some(Value::Unknown),
            Expr::Compare(compare) => {
                let membership = |op: &ast::CmpOp| matches!(op, ast::CmpOp::In | ast::CmpOp::NotIn);
                let literals = |expr: &Expr| match expr {
                    Expr::Tuple(tuple) => tuple
                        .elts
                        .iter()
                        .all(|element| matches!(element, Expr::Constant(_))),
                    Expr::List(list) => list
                        .elts
                        .iter()
                        .all(|element| matches!(element, Expr::Constant(_))),
                    _ => false,
                };
                (quiet(&compare.left)
                    && compare
                        .ops
                        .iter()
                        .zip(&compare.comparators)
                        .all(|(op, right)| {
                            if membership(op) {
                                literals(right)
                            } else {
                                quiet(right)
                            }
                        }))
                .then_some(Value::Unknown)
            }
            Expr::Tuple(tuple) => tuple.elts.iter().all(quiet).then_some(Value::Unknown),
            Expr::List(list) => list.elts.iter().all(quiet).then_some(Value::Unknown),
            Expr::Call(call) if call.keywords.is_empty() => match call.func.as_ref() {
                Expr::Attribute(attribute) if call.args.is_empty() => {
                    let Expr::Name(receiver) = attribute.value.as_ref() else {
                        return None;
                    };
                    let method = attribute.attr.as_str();
                    match locals.get(receiver.id.as_str())? {
                        Value::Unknown | Value::Caught => None,
                        Value::Stream if READS.contains(&method) => Some(Value::Builtin),
                        Value::Nothing if !method.starts_with("__") => {
                            (!caught.is_empty()).then_some(Value::Builtin)
                        }
                        _ => (caught.contains(&method)
                            || !caught.is_empty() && READS.contains(&method))
                        .then_some(Value::Builtin),
                    }
                }
                Expr::Name(function)
                    if function.id.as_str() == "isinstance" && self.is_builtin("isinstance") =>
                {
                    let [subject, class] = call.args.as_slice() else {
                        return None;
                    };
                    let classes = match class {
                        Expr::Tuple(tuple) => tuple.elts.as_slice(),
                        _ => std::slice::from_ref(class),
                    };
                    let known = classes.iter().all(|class| {
                        matches!(class, Expr::Name(name) if matches!(
                            name.id.as_str(),
                            "bool" | "bytes" | "dict" | "float" | "int" | "list" | "set" | "str" | "tuple"
                        ) && self.is_builtin(name.id.as_str()))
                    });
                    (known && quiet(subject)).then_some(Value::Unknown)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The truth of a condition the call's literals decide.
    fn truth(&self, test: &Expr, locals: &Locals) -> Option<bool> {
        match test {
            Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => {
                self.truth(&unary.operand, locals).map(|truth| !truth)
            }
            Expr::BoolOp(operation) => {
                let ends = operation.op == ast::BoolOp::Or;
                let mut known = Some(!ends);
                for value in &operation.values {
                    match self.truth(value, locals) {
                        Some(truth) if truth == ends => return known.map(|_| ends),
                        Some(_) => {}
                        None => known = None,
                    }
                }
                known
            }
            Expr::Compare(compare) => {
                let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
                else {
                    return None;
                };
                let left = self.value(&compare.left, locals, NONE_CAUGHT)?;
                let right = self.value(right, locals, NONE_CAUGHT)?;
                compared(&left, *op, &right)
            }
            _ => match self.value(test, locals, NONE_CAUGHT)? {
                Value::Int(number) => Some(number != 0),
                Value::Text(text) => Some(!text.is_empty()),
                Value::Nothing => Some(false),
                Value::Stream | Value::Builtin | Value::Caught | Value::Unknown => None,
            },
        }
    }
}

/// The values `after` agrees on, with a name one of them leaves unbound left
/// out. `Ends` when no path goes on.
fn join(after: Vec<Locals>, locals: &mut Locals) -> Flow {
    let mut paths = after.into_iter();
    let Some(mut joined) = paths.next() else {
        return Flow::Ends;
    };
    for path in paths {
        joined.retain(|name, _| path.contains_key(name));
        for (name, value) in &mut joined {
            if path.get(name) != Some(value) {
                *value = Value::Unknown;
            }
        }
    }
    *locals = joined;
    Flow::Continues
}

/// Every name an assignment in `body` binds, unpacked ones included.
fn assigned_names(body: &[Stmt]) -> BTreeSet<String> {
    fn collect(target: &Expr, names: &mut BTreeSet<String>) {
        match target {
            Expr::Name(name) => {
                names.insert(name.id.to_string());
            }
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|inner| collect(inner, names)),
            Expr::List(list) => list.elts.iter().for_each(|inner| collect(inner, names)),
            Expr::Starred(starred) => collect(&starred.value, names),
            _ => {}
        }
    }
    let mut names = BTreeSet::new();
    visit_statements(body, &mut |stmt| {
        if let Stmt::Assign(assign) = stmt {
            assign
                .targets
                .iter()
                .for_each(|target| collect(target, &mut names));
        }
    });
    names
}

/// The names direct top-level statements bind, and those of them an import or
/// a `class` binds. One inside an `if` or `try` may be missing.
fn top_level_names(body: &[Stmt]) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut names = BTreeSet::new();
    let mut classes = BTreeSet::new();
    for stmt in body {
        match stmt {
            Stmt::FunctionDef(function) => {
                names.insert(function.name.to_string());
            }
            Stmt::ClassDef(class) => {
                classes.insert(class.name.to_string());
            }
            Stmt::Assign(assign) => names.extend(assign.targets.iter().filter_map(name_of)),
            Stmt::AnnAssign(assign) if assign.value.is_some() => {
                names.extend(name_of(&assign.target));
            }
            Stmt::Import(import) => classes.extend(import.names.iter().map(|alias| {
                let name = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                name.split('.').next().unwrap_or(name).to_string()
            })),
            Stmt::ImportFrom(import) => classes.extend(
                import
                    .names
                    .iter()
                    .map(|alias| alias.asname.as_ref().unwrap_or(&alias.name).to_string()),
            ),
            _ => {}
        }
    }
    names.extend(classes.iter().cloned());
    (names, classes)
}

fn name_of(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        _ => None,
    }
}

/// Whether a test that expects `class` may pass on the builtin `raised`. A
/// class that is no builtin exception counts as one it may.
fn takes(class: &str, raised: &str) -> bool {
    if class != "BaseException" && builtin_exception_parent(class).is_none() {
        return true;
    }
    let mut raised = Some(raised);
    while let Some(name) = raised {
        if name == class {
            return true;
        }
        raised = builtin_exception_parent(name);
    }
    false
}

/// `-1`, `+1.5` or `~1`: a sign on anything else raises.
pub(super) fn is_signed_number(unary: &ast::ExprUnaryOp) -> bool {
    let Expr::Constant(constant) = unary.operand.as_ref() else {
        return false;
    };
    match unary.op {
        ast::UnaryOp::Not => true,
        ast::UnaryOp::Invert => matches!(constant.value, ast::Constant::Int(_)),
        ast::UnaryOp::UAdd | ast::UnaryOp::USub => {
            matches!(
                constant.value,
                ast::Constant::Int(_) | ast::Constant::Float(_)
            )
        }
    }
}

fn compared(left: &Value, op: ast::CmpOp, right: &Value) -> Option<bool> {
    use std::cmp::Ordering;
    match (left, right) {
        (Value::Int(left), Value::Int(right)) => {
            let order = left.cmp(right);
            match op {
                ast::CmpOp::Eq => Some(order == Ordering::Equal),
                ast::CmpOp::NotEq => Some(order != Ordering::Equal),
                ast::CmpOp::Lt => Some(order == Ordering::Less),
                ast::CmpOp::LtE => Some(order != Ordering::Greater),
                ast::CmpOp::Gt => Some(order == Ordering::Greater),
                ast::CmpOp::GtE => Some(order != Ordering::Less),
                _ => None,
            }
        }
        (Value::Text(left), Value::Text(right)) => match op {
            ast::CmpOp::Eq => Some(left == right),
            ast::CmpOp::NotEq => Some(left != right),
            _ => None,
        },
        (Value::Unknown, _) | (_, Value::Unknown) => None,
        (value, Value::Nothing) => match op {
            ast::CmpOp::Is | ast::CmpOp::Eq => Some(*value == Value::Nothing),
            ast::CmpOp::IsNot | ast::CmpOp::NotEq => Some(*value != Value::Nothing),
            _ => None,
        },
        _ => None,
    }
}

/// The value of an argument or constant as written.
fn literal(expr: &Expr) -> Value {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Int(number) => i64::try_from(number).map_or(Value::Builtin, Value::Int),
            ast::Constant::Str(text) => Value::Text(text.clone()),
            ast::Constant::None => Value::Nothing,
            _ => Value::Builtin,
        },
        Expr::UnaryOp(unary) => match (unary.op, literal(&unary.operand)) {
            (ast::UnaryOp::USub, Value::Int(number)) => {
                number.checked_neg().map_or(Value::Builtin, Value::Int)
            }
            (_, Value::Unknown) => Value::Unknown,
            _ => Value::Builtin,
        },
        // The caller admits no call but `io.StringIO` / `io.BytesIO`.
        Expr::Call(_) => Value::Stream,
        _ => Value::Unknown,
    }
}

fn handler_classes(handler: &ast::ExceptHandler) -> Vec<String> {
    let ast::ExceptHandler::ExceptHandler(clause) = handler;
    let classes = match clause.type_.as_deref() {
        Some(Expr::Tuple(tuple)) => tuple.elts.as_slice(),
        Some(class) => std::slice::from_ref(class),
        None => &[],
    };
    classes
        .iter()
        .filter_map(|class| match class {
            Expr::Name(name) => Some(name.id.to_string()),
            _ => None,
        })
        .collect()
}

fn offsets(range: ast::text_size::TextRange) -> (usize, usize) {
    (usize::from(range.start()), usize::from(range.end()))
}

fn statement_expr_call(stmt: &Stmt) -> Option<&ast::ExprCall> {
    match stmt {
        Stmt::Expr(expr) => match expr.value.as_ref() {
            Expr::Call(call) => Some(call),
            _ => None,
        },
        _ => None,
    }
}

fn call_matches_callee(call: &ast::ExprCall, callee: &str) -> bool {
    if crate::analysis::language::python::expr_full_name(call.func.as_ref()).as_deref()
        == Some(callee)
    {
        return true;
    }
    matches!(
        call.func.as_ref(),
        Expr::Name(name) if name.id.as_str() == callee
    )
}

/// Whether a statement definitely ends the `pytest.raises` body because the
/// expected exception was raised (#22171 review).
pub(crate) struct OwnerRunRaisesTerminator {
    run: OwnerRun,
    witness: String,
    expected: Vec<String>,
}

impl OwnerRunRaisesTerminator {
    pub(crate) fn read(
        owner: &PythonOwner,
        owner_source: &str,
        raise_line: usize,
        witness_callee: &str,
        expected: Vec<String>,
    ) -> Option<Self> {
        let Ok(Mod::Module(module)) =
            crate::analysis::language::python::source_facts::parse_module_result(
                &owner.file,
                owner_source,
            )
        else {
            return None;
        };
        let bindings = ModuleBindingFacts::of(owner_source, &module.body);
        let run = OwnerRun::read(owner, owner_source, &module.body, bindings, raise_line)?;
        Some(Self {
            run,
            witness: witness_callee.to_string(),
            expected,
        })
    }

    pub(crate) fn terminates(&self, stmt: &Stmt) -> bool {
        let Some(call) = statement_expr_call(stmt) else {
            return false;
        };
        if !call_matches_callee(call, &self.witness) {
            return false;
        }
        self.run.raises_only_by_statement(call, &self.expected)
    }
}
