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
//! - a method called with no arguments on a value built from literals (`None`,
//!   `io.StringIO("x")`), in that body or as a read of a literal stream.
//!
//! Not read: an operator (`==`, `<`, truth) that an argument's own class
//! defines and that raises.

use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::exception_variant::builtin_exception_parent;
use crate::analysis::language::python::module_constants::{ModuleBindingFacts, visit_statements};
use crate::analysis::language::python::source_utils::{
    SourceText, line_for_range_end, line_for_range_start,
};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::collections::{BTreeMap, btree_map::Entry};

/// The owner's definition and where its changed raise is.
pub(super) struct OwnerRun {
    function: ast::StmtFunctionDef,
    raise_range: (usize, usize),
    is_method: bool,
    isinstance_is_builtin: bool,
    /// Exception names its handlers use that the module binds itself.
    rebound_classes: Vec<String>,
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
    Unknown,
}

type Locals = BTreeMap<String, Value>;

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
        bindings: &ModuleBindingFacts,
        raise_line: usize,
    ) -> Option<Self> {
        let text = SourceText::new(source);
        let is_owner = |function: &&ast::StmtFunctionDef| {
            function.name.as_str() == owner.name
                && line_for_range_start(&text, function.range) == owner.start_line
        };
        let function = body
            .iter()
            .flat_map(|stmt| match stmt {
                Stmt::ClassDef(class) => class.body.as_slice(),
                _ => std::slice::from_ref(stmt),
            })
            .filter_map(|stmt| match stmt {
                Stmt::FunctionDef(function) => Some(function),
                _ => None,
            })
            .find(is_owner)?;
        // A decorator may run anything around the call.
        if !function.decorator_list.is_empty() {
            return None;
        }
        let mut raise_range = None;
        let mut rebound_classes = Vec::new();
        visit_statements(&function.body, &mut |stmt| match stmt {
            Stmt::Raise(raise)
                if line_for_range_start(&text, raise.range) <= raise_line
                    && raise_line <= line_for_range_end(&text, raise.range) =>
            {
                raise_range = Some(offsets(raise.range()));
            }
            Stmt::Try(statement) => {
                for name in statement.handlers.iter().flat_map(handler_classes) {
                    if !bindings.unbound(&name) {
                        rebound_classes.push(name);
                    }
                }
            }
            _ => {}
        });
        Some(Self {
            function: function.clone(),
            raise_range: raise_range?,
            is_method: !owner.class_path.is_empty(),
            isinstance_is_builtin: bindings.unbound("isinstance"),
            rebound_classes,
        })
    }

    /// Whether `call`, under a test that expects one of `expected`, raises
    /// only at a `raise` or `assert` statement.
    pub(super) fn raises_only_by_statement(
        &self,
        call: &ast::ExprCall,
        expected: &[String],
    ) -> bool {
        self.bind(call).is_some_and(|mut locals| {
            self.block(&self.function.body, &mut locals, expected, false) != Flow::MayRaise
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

    fn block(&self, body: &[Stmt], locals: &mut Locals, expected: &[String], caught: bool) -> Flow {
        for stmt in body {
            match self.statement(stmt, locals, expected, caught) {
                Flow::Continues => {}
                flow => return flow,
            }
        }
        Flow::Continues
    }

    /// `caught` holds in the body of the `try` whose handler holds the raise.
    fn statement(
        &self,
        stmt: &Stmt,
        locals: &mut Locals,
        expected: &[String],
        caught: bool,
    ) -> Flow {
        let quiet =
            |value: &Expr, locals: &Locals, flow: Flow| match self.value(value, locals, caught) {
                Some(_) => flow,
                None => Flow::MayRaise,
            };
        match stmt {
            Stmt::Pass(_) | Stmt::Global(_) | Stmt::Nonlocal(_) => Flow::Continues,
            // Its text is read with the module's other raises.
            Stmt::Raise(raise) => match &raise.cause {
                Some(cause) => quiet(cause, locals, Flow::Ends),
                None => Flow::Ends,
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

    /// Runs each arm from the same values; one that differs after is unknown.
    fn arms(
        &self,
        arms: &[&[Stmt]],
        locals: &mut Locals,
        expected: &[String],
        caught: bool,
    ) -> Flow {
        let before = locals.clone();
        let mut flow = Flow::Ends;
        for arm in arms {
            let mut after = before.clone();
            match self.block(arm, &mut after, expected, caught) {
                Flow::MayRaise => return Flow::MayRaise,
                Flow::Continues => flow = Flow::Continues,
                Flow::Ends => {}
            }
            for (name, value) in after {
                if before.get(&name) != Some(&value) {
                    locals.insert(name, Value::Unknown);
                }
            }
        }
        flow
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
        let handler = statement
            .handlers
            .iter()
            .find(|handler| holds_raise(handler));
        let covered = handler.is_some_and(|handler| self.takes_every(handler, expected));
        let mut flow = Flow::Continues;
        if covered {
            // Whatever the body raises for this test reaches the handler.
            visit_statements(&statement.body, &mut |stmt| {
                if let Stmt::Assign(assign) = stmt {
                    for target in &assign.targets {
                        if let Expr::Name(name) = target {
                            locals.insert(name.id.to_string(), Value::Unknown);
                        }
                    }
                }
            });
            // A statement form that binds otherwise is not followed.
            if statement.body.iter().any(|stmt| {
                !matches!(
                    stmt,
                    Stmt::Assign(_) | Stmt::Expr(_) | Stmt::Return(_) | Stmt::Pass(_)
                )
            }) {
                return Flow::MayRaise;
            }
        } else {
            flow = self.arms(&[&statement.body], locals, expected, handler.is_some());
        }
        if flow == Flow::MayRaise {
            return flow;
        }
        let handlers: Vec<&[Stmt]> = statement
            .handlers
            .iter()
            .map(|ast::ExceptHandler::ExceptHandler(handler)| handler.body.as_slice())
            .collect();
        if self.arms(&handlers, locals, expected, false) == Flow::MayRaise {
            return Flow::MayRaise;
        }
        for body in [&statement.orelse, &statement.finalbody] {
            if self.arms(&[body], locals, expected, false) == Flow::MayRaise {
                return Flow::MayRaise;
            }
        }
        // Another path through the statement may still run what follows.
        Flow::Continues
    }

    fn takes_every(&self, handler: &ast::ExceptHandler, expected: &[String]) -> bool {
        let ast::ExceptHandler::ExceptHandler(clause) = handler;
        if clause.type_.is_none() {
            return true;
        }
        let taken = handler_classes(handler);
        !expected.is_empty()
            && !taken.iter().any(|name| self.rebound_classes.contains(name))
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
    fn value(&self, expr: &Expr, locals: &Locals, caught: bool) -> Option<Value> {
        let quiet = |expr: &Expr| self.value(expr, locals, caught).is_some();
        match expr {
            Expr::Constant(_) => Some(literal(expr)),
            Expr::UnaryOp(unary) => match unary.op {
                ast::UnaryOp::Not => quiet(&unary.operand).then_some(Value::Builtin),
                _ => matches!(unary.operand.as_ref(), Expr::Constant(_)).then(|| literal(expr)),
            },
            Expr::Name(name) => Some(
                locals
                    .get(name.id.as_str())
                    .cloned()
                    .unwrap_or(Value::Unknown),
            ),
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
                    let reads = matches!(
                        attribute.attr.as_str(),
                        "read" | "readline" | "readlines" | "getvalue"
                    );
                    match locals.get(receiver.id.as_str())? {
                        Value::Unknown => None,
                        Value::Stream if reads => Some(Value::Builtin),
                        _ => caught.then_some(Value::Builtin),
                    }
                }
                Expr::Name(function)
                    if function.id.as_str() == "isinstance" && self.isinstance_is_builtin =>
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
                        ))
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
                let left = self.value(&compare.left, locals, false)?;
                let right = self.value(right, locals, false)?;
                compared(&left, *op, &right)
            }
            _ => match self.value(test, locals, false)? {
                Value::Int(number) => Some(number != 0),
                Value::Text(text) => Some(!text.is_empty()),
                Value::Nothing => Some(false),
                Value::Stream | Value::Builtin | Value::Unknown => None,
            },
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
