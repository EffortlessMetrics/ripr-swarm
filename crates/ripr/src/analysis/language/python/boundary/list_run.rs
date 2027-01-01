//! A changed condition over a list the test writes out, decided by running the
//! owner on that list (#21980).
//!
//! ```python
//! def evens(xs):
//!     out = []
//!     for x in xs:
//!         if x % 2 == 0:          # changed to `== 1`
//!             out.append(x)
//!     return out
//! ```
//!
//! `assert evens([1, 2, 3]) == [2]` catches the edit, but no single operand of
//! the condition is an input of the call, so the boundary reader cannot place
//! it. This interprets the owner's body on the call's literal arguments, once
//! with the old condition and once with the new, and credits the call when the
//! two results differ and the test's assertion can see it (`seen.rs`):
//! `assert len(evens([1, 2])) == 1` holds for both. A test that passes on
//! neither version catches nothing either.
//!
//! It only ever adds credit, so any doubt is no answer: the language read is a
//! closed set of statements, operators and builtins over integers, booleans,
//! strings, `None` and lists of them, and one name, call or operation outside
//! it, or too many steps, ends the reading.

use super::super::approx_band::parse_expression;
use super::super::module_constants::ModuleBindingFacts;
use super::super::module_value::names_may_differ;
use super::super::source_facts::parse_module_result;
use super::super::truthiness_swap::strip_trailing_comment;
use super::super::{OwnerKind, PythonOwner};
use super::CallRow;
use super::guarded_rebinding::owner_function;
use rustpython_parser::ast::{self, CmpOp, Constant, Expr, Mod, Operator, Ranged, Stmt};
use std::cmp::Ordering;
use std::collections::BTreeMap;

mod seen;

/// Statements and expressions one run may read.
const STEP_LIMIT: usize = 5_000;

#[derive(Clone, Debug)]
pub(super) enum Value {
    None,
    Bool(bool),
    Int(i128),
    Text(String),
    List(Vec<Value>),
    Tuple(Vec<Value>),
}

/// How a call ends, or how one statement hands on.
#[derive(Debug)]
enum Flow {
    Next,
    Break,
    Continue,
    Return(Value),
    Raise,
}

/// What the two versions of the condition change in one call.
pub(super) enum Difference {
    /// Only one version raises.
    Raises,
    Results {
        old: Value,
        new: Value,
    },
}

/// The owner and its two versions of the changed condition.
pub(super) struct ListRun {
    parameters: Vec<String>,
    body: Vec<Stmt>,
    /// Where the changed condition starts in the parsed module.
    condition: u32,
    old: Expr,
    module: ModuleBindingFacts,
    /// The literal defaults, read from the signature: a default that is a name
    /// (`out=_1`) is no value here.
    defaults: BTreeMap<String, Value>,
}

impl ListRun {
    pub(super) fn read(
        line_text: &str,
        old_line_text: &str,
        owner: &PythonOwner,
        source: &str,
    ) -> Option<Self> {
        let skip = match owner.owner_kind {
            Some(OwnerKind::Function) => 0,
            Some(OwnerKind::Method) => 1,
            _ => return None,
        };
        let old = header_condition(old_line_text)?;
        if flag_beside_a_length(&old, &header_condition(line_text)?) || names_may_differ(source) {
            return None;
        }
        let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
            return None;
        };
        let function = owner_function(&module.body, source, owner)?;
        if !function.decorator_list.is_empty()
            || function.args.vararg.is_some()
            || function.args.kwarg.is_some()
        {
            return None;
        }
        let bindings = ModuleBindingFacts::of(source, &module.body);
        // `pick.__defaults__ = ..` or a second `def pick` runs another body.
        if bindings.assigns_dunder() || (skip == 0 && !bindings.bound_once(&owner.name)) {
            return None;
        }
        let mut found = Vec::new();
        conditions_on(&function.body, line_text.trim(), source, &mut found);
        let [condition] = found.as_slice() else {
            return None;
        };
        Some(Self {
            parameters: owner
                .parameters
                .iter()
                .skip(skip)
                .map(|parameter| parameter.name.clone())
                .collect(),
            condition: *condition,
            old,
            module: bindings,
            defaults: function
                .args
                .posonlyargs
                .iter()
                .chain(&function.args.args)
                .chain(&function.args.kwonlyargs)
                .filter_map(|arg| {
                    let value = literal(arg.default.as_deref()?)?;
                    Some((arg.def.arg.to_string(), value))
                })
                .collect(),
            body: function.body.clone(),
        })
    }

    fn run(&self, row: &CallRow, old: bool) -> Option<Flow> {
        Machine {
            owner: self,
            old,
            names: self.arguments(row)?,
            result: None,
            steps: 0,
        }
        .block(&self.body)
    }

    /// How the call of `row` certainly ends differently on the two versions.
    pub(super) fn difference(&self, row: &CallRow) -> Option<Difference> {
        match (self.run(row, true), self.run(row, false)) {
            (Some(Flow::Raise), Some(Flow::Return(_) | Flow::Next))
            | (Some(Flow::Return(_) | Flow::Next), Some(Flow::Raise)) => Some(Difference::Raises),
            (Some(old), Some(new)) => {
                let (old, new) = (returned(old)?, returned(new)?);
                (!equal(&old, &new)?).then_some(Difference::Results { old, new })
            }
            _ => None,
        }
    }

    fn arguments(&self, row: &CallRow) -> Option<BTreeMap<String, Value>> {
        self.parameters
            .iter()
            .map(|name| {
                let value = if let Some(items) = row.elements.get(name) {
                    // `lengths` holds lists and tuples only, not sets.
                    (row.lengths.get(name) == Some(&items.len())).then_some(())?;
                    Value::List(
                        items
                            .iter()
                            .map(|item| literal(&parse_expression(item)?))
                            .collect::<Option<_>>()?,
                    )
                } else if row.lengths.get(name) == Some(&0) {
                    Value::List(Vec::new())
                } else {
                    let binding = row.bindings.get(name)?;
                    if binding.from_default {
                        self.defaults.get(name)?.clone()
                    } else {
                        literal(&parse_expression(&binding.value)?)?
                    }
                };
                Some((name.clone(), value))
            })
            .collect()
    }
}

fn returned(flow: Flow) -> Option<Value> {
    match flow {
        Flow::Return(value) => Some(value),
        Flow::Next => Some(Value::None),
        _ => None,
    }
}

/// Whether the edit adds a named flag beside a length comparison. That edit has
/// its own reader (`added_flag.rs`), which also checks the whole test and the
/// writes of other files, so its silence stands.
fn flag_beside_a_length(old: &Expr, new: &Expr) -> bool {
    fn bare(mut expr: &Expr) -> &Expr {
        loop {
            expr = match expr {
                Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => &unary.operand,
                Expr::Call(call) => match (call.func.as_ref(), call.args.as_slice()) {
                    (Expr::Name(name), [argument]) if name.id.as_str() == "bool" => argument,
                    _ => return expr,
                },
                _ => return expr,
            };
        }
    }
    let Expr::Compare(compare) = bare(old) else {
        return false;
    };
    let measures = |expr: &Expr| {
        matches!(expr, Expr::Call(call)
            if matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "len"))
    };
    let Expr::BoolOp(chain) = bare(new) else {
        return false;
    };
    (measures(&compare.left) || compare.comparators.iter().any(measures))
        && chain
            .values
            .iter()
            .any(|value| matches!(value, Expr::Name(_)))
}

/// The condition text of a line that is exactly one `if` / `elif` header.
fn header_condition(line: &str) -> Option<Expr> {
    let line = strip_trailing_comment(line).trim();
    let condition = line
        .strip_prefix("if ")
        .or_else(|| line.strip_prefix("elif "))?;
    parse_expression(condition.trim_end().strip_suffix(':')?)
}

/// The offsets of the `if` conditions that sit on a line reading `line`.
fn conditions_on(block: &[Stmt], line: &str, source: &str, found: &mut Vec<u32>) {
    use rustpython_parser::ast::Ranged;
    for stmt in block {
        match stmt {
            Stmt::If(branch) => {
                let start = branch.test.range().start().to_u32();
                let at = start as usize;
                let from = source[..at].rfind('\n').map_or(0, |end| end + 1);
                let to = source[at..].find('\n').map_or(source.len(), |end| at + end);
                if source[from..to].trim() == line {
                    found.push(start);
                }
                conditions_on(&branch.body, line, source, found);
                conditions_on(&branch.orelse, line, source, found);
            }
            Stmt::For(repeat) => {
                conditions_on(&repeat.body, line, source, found);
                conditions_on(&repeat.orelse, line, source, found);
            }
            _ => {}
        }
    }
}

struct Machine<'a> {
    owner: &'a ListRun,
    /// Whether this run takes the old condition.
    old: bool,
    names: BTreeMap<String, Value>,
    /// The owner call inside a test's expression, and what it returns.
    result: Option<(ast::text_size::TextRange, Value)>,
    steps: usize,
}

impl Machine<'_> {
    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= STEP_LIMIT).then_some(())
    }

    fn block(&mut self, block: &[Stmt]) -> Option<Flow> {
        for stmt in block {
            self.step()?;
            match self.statement(stmt)? {
                Flow::Next => {}
                leaves => return Some(leaves),
            }
        }
        Some(Flow::Next)
    }

    fn statement(&mut self, stmt: &Stmt) -> Option<Flow> {
        match stmt {
            Stmt::Pass(_) => {}
            Stmt::Break(_) => return Some(Flow::Break),
            Stmt::Continue(_) => return Some(Flow::Continue),
            Stmt::Return(leave) => {
                return Some(Flow::Return(match &leave.value {
                    Some(value) => self.value(value)?,
                    None => Value::None,
                }));
            }
            Stmt::Raise(_) => return Some(Flow::Raise),
            Stmt::Expr(expr) => match expr.value.as_ref() {
                Expr::Constant(_) => {}
                Expr::Call(call) => self.append(call)?,
                _ => return None,
            },
            Stmt::Assign(assign) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return None;
                };
                self.bind(target.id.as_str(), &assign.value)?;
            }
            Stmt::AnnAssign(assign) => {
                let Expr::Name(target) = assign.target.as_ref() else {
                    return None;
                };
                self.bind(target.id.as_str(), assign.value.as_deref()?)?;
            }
            Stmt::AugAssign(assign) => {
                let Expr::Name(target) = assign.target.as_ref() else {
                    return None;
                };
                let left = self.names.get(target.id.as_str())?.clone();
                let right = self.value(&assign.value)?;
                // `xs += ys` changes a list other names may hold.
                if matches!(left, Value::List(_)) {
                    return None;
                }
                let value = operate(&left, &assign.op, &right)?;
                self.names.insert(target.id.to_string(), value);
            }
            Stmt::If(branch) => {
                let owner = self.owner;
                let changed = branch.test.range().start().to_u32() == owner.condition;
                let test = if self.old && changed {
                    &owner.old
                } else {
                    branch.test.as_ref()
                };
                let arm = if truth(&self.value(test)?) {
                    &branch.body
                } else {
                    &branch.orelse
                };
                return self.block(arm);
            }
            Stmt::For(repeat) => return self.repeat(repeat),
            _ => return None,
        }
        Some(Flow::Next)
    }

    fn repeat(&mut self, repeat: &ast::StmtFor) -> Option<Flow> {
        let Expr::Name(target) = repeat.target.as_ref() else {
            return None;
        };
        // A copy, so the body must not append to the list it walks.
        let walked = match repeat.iter.as_ref() {
            Expr::Name(name) => Some(name.id.as_str()),
            _ => None,
        };
        let items = items(self.value(&repeat.iter)?)?;
        let length = items.len();
        for item in items {
            self.names.insert(target.id.to_string(), item);
            match self.block(&repeat.body)? {
                Flow::Next | Flow::Continue => {}
                Flow::Break => return Some(Flow::Next),
                leaves => return Some(leaves),
            }
            if let Some(Value::List(now)) = walked.and_then(|name| self.names.get(name))
                && now.len() != length
            {
                return None;
            }
        }
        self.block(&repeat.orelse)
    }

    /// Two names for one list would see each other's `append`, so a list is
    /// bound only where the expression builds it.
    fn bind(&mut self, name: &str, value: &Expr) -> Option<()> {
        let read = self.value(value)?;
        if matches!(read, Value::List(_))
            && !matches!(value, Expr::List(_) | Expr::Call(_) | Expr::BinOp(_))
        {
            return None;
        }
        self.names.insert(name.to_string(), read);
        Some(())
    }

    fn append(&mut self, call: &ast::ExprCall) -> Option<()> {
        let Expr::Attribute(method) = call.func.as_ref() else {
            return None;
        };
        let (Expr::Name(list), "append", [item], []) = (
            method.value.as_ref(),
            method.attr.as_str(),
            call.args.as_slice(),
            call.keywords.as_slice(),
        ) else {
            return None;
        };
        let item = self.scalar(item)?;
        let Value::List(items) = self.names.get_mut(list.id.as_str())? else {
            return None;
        };
        items.push(item);
        Some(())
    }

    /// A value held by another list: never itself a list, for the same reason
    /// as [`Self::bind`].
    fn scalar(&mut self, expr: &Expr) -> Option<Value> {
        self.value(expr)
            .filter(|value| !matches!(value, Value::List(_)))
    }

    fn value(&mut self, expr: &Expr) -> Option<Value> {
        self.step()?;
        if let Some((call, value)) = &self.result
            && expr.range() == *call
        {
            return Some(value.clone());
        }
        match expr {
            Expr::Constant(_) => literal(expr),
            Expr::Name(name) => self.names.get(name.id.as_str()).cloned(),
            Expr::List(list) => list
                .elts
                .iter()
                .map(|item| self.scalar(item))
                .collect::<Option<_>>()
                .map(Value::List),
            Expr::Tuple(tuple) => tuple
                .elts
                .iter()
                .map(|item| self.scalar(item))
                .collect::<Option<_>>()
                .map(Value::Tuple),
            Expr::UnaryOp(unary) => {
                let operand = self.value(&unary.operand)?;
                match (unary.op, operand) {
                    (ast::UnaryOp::Not, operand) => Some(Value::Bool(!truth(&operand))),
                    (ast::UnaryOp::USub, operand) => {
                        integer(&operand)?.checked_neg().map(Value::Int)
                    }
                    _ => None,
                }
            }
            Expr::BinOp(operation) => {
                let left = self.value(&operation.left)?;
                let right = self.value(&operation.right)?;
                operate(&left, &operation.op, &right)
            }
            Expr::BoolOp(operation) => {
                let stops_on = matches!(operation.op, ast::BoolOp::Or);
                let mut last = None;
                for value in &operation.values {
                    let value = self.value(value)?;
                    if truth(&value) == stops_on {
                        return Some(value);
                    }
                    last = Some(value);
                }
                last
            }
            Expr::IfExp(choice) => {
                if truth(&self.value(&choice.test)?) {
                    self.value(&choice.body)
                } else {
                    self.value(&choice.orelse)
                }
            }
            Expr::Compare(compare) => {
                let mut left = self.value(&compare.left)?;
                for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                    let right = self.value(right)?;
                    if !holds(&left, op, &right)? {
                        return Some(Value::Bool(false));
                    }
                    left = right;
                }
                Some(Value::Bool(true))
            }
            Expr::Subscript(subscript) => {
                let held = items(self.value(&subscript.value)?)?;
                let index = integer(&self.value(&subscript.slice)?)?;
                let length = i128::try_from(held.len()).ok()?;
                let index = if index < 0 { index + length } else { index };
                held.get(usize::try_from(index).ok()?).cloned()
            }
            Expr::Call(call) => self.builtin(call),
            _ => None,
        }
    }

    fn builtin(&mut self, call: &ast::ExprCall) -> Option<Value> {
        let (Expr::Name(function), []) = (call.func.as_ref(), call.keywords.as_slice()) else {
            return None;
        };
        let function = function.id.as_str();
        if self.names.contains_key(function) || !self.owner.module.unbound(function) {
            return None;
        }
        let mut arguments = call
            .args
            .iter()
            .map(|argument| self.value(argument))
            .collect::<Option<Vec<_>>>()?;
        if let ("min" | "max", [_, _, ..]) = (function, arguments.as_slice()) {
            arguments = vec![Value::List(arguments)];
        }
        let [argument] = <[Value; 1]>::try_from(arguments).ok()?;
        match function {
            // Copies, which only a test's expression makes here.
            "list" if self.result.is_some() => items(argument).map(Value::List),
            "tuple" if self.result.is_some() => items(argument).map(Value::Tuple),
            // A set's items, once each and in order.
            "sorted" | "set" if self.result.is_some() => {
                let mut held = items(argument)?;
                if held.iter().any(|item| order(item, &held[0]).is_none()) {
                    return None;
                }
                held.sort_by(|left, right| order(left, right).unwrap_or(Ordering::Equal));
                if function == "set" {
                    held.dedup_by(|left, right| equal(left, right) == Some(true));
                    return Some(Value::Tuple(held));
                }
                Some(Value::List(held))
            }
            "abs" => integer(&argument)?.checked_abs().map(Value::Int),
            "len" => {
                let length = match argument {
                    Value::Text(text) => text.chars().count(),
                    held => items(held)?.len(),
                };
                i128::try_from(length).ok().map(Value::Int)
            }
            "sum" => items(argument)?
                .iter()
                .try_fold(0i128, |total, item| total.checked_add(integer(item)?))
                .map(Value::Int),
            "min" | "max" => {
                let wanted = if function == "min" {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
                let mut held = items(argument)?.into_iter();
                let first = held.next()?;
                held.try_fold(first, |best, item| {
                    Some(if order(&item, &best)? == wanted {
                        item
                    } else {
                        best
                    })
                })
            }
            _ => None,
        }
    }
}

fn literal(expr: &Expr) -> Option<Value> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::None => Some(Value::None),
            Constant::Bool(value) => Some(Value::Bool(*value)),
            Constant::Int(value) => value.to_string().parse().ok().map(Value::Int),
            // The parser reads every lone surrogate as U+FFFD.
            Constant::Str(value) if !value.contains(char::REPLACEMENT_CHARACTER) => {
                Some(Value::Text(value.clone()))
            }
            _ => None,
        },
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub) => {
            integer(&literal(&unary.operand)?)?
                .checked_neg()
                .map(Value::Int)
        }
        _ => None,
    }
}

fn items(value: Value) -> Option<Vec<Value>> {
    match value {
        Value::List(items) | Value::Tuple(items) => Some(items),
        _ => None,
    }
}

fn truth(value: &Value) -> bool {
    match value {
        Value::None => false,
        Value::Bool(value) => *value,
        Value::Int(value) => *value != 0,
        Value::Text(value) => !value.is_empty(),
        Value::List(items) | Value::Tuple(items) => !items.is_empty(),
    }
}

/// A Python integer, where `True == 1`.
fn integer(value: &Value) -> Option<i128> {
    match value {
        Value::Bool(value) => Some(i128::from(*value)),
        Value::Int(value) => Some(*value),
        _ => None,
    }
}

fn operate(left: &Value, op: &Operator, right: &Value) -> Option<Value> {
    if let (Value::Text(left), Operator::Add, Value::Text(right)) = (left, op, right) {
        return Some(Value::Text(format!("{left}{right}")));
    }
    let (left, right) = (integer(left)?, integer(right)?);
    match op {
        Operator::Add => left.checked_add(right),
        Operator::Sub => left.checked_sub(right),
        Operator::Mult => left.checked_mul(right),
        // Python rounds down, which is Euclid's rule for a positive divisor.
        Operator::FloorDiv if right > 0 => Some(left.div_euclid(right)),
        Operator::Mod if right > 0 => Some(left.rem_euclid(right)),
        _ => None,
    }
    .map(Value::Int)
}

fn equal(left: &Value, right: &Value) -> Option<bool> {
    Some(match (left, right) {
        (Value::None, Value::None) => true,
        (Value::Text(left), Value::Text(right)) => left == right,
        (Value::List(left), Value::List(right)) | (Value::Tuple(left), Value::Tuple(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .map(|(left, right)| equal(left, right))
                    .collect::<Option<Vec<_>>>()?
                    .into_iter()
                    .all(|same| same)
        }
        _ => match (integer(left), integer(right)) {
            (Some(left), Some(right)) => left == right,
            // Values of different kinds are never equal.
            _ => false,
        },
    })
}

fn order(left: &Value, right: &Value) -> Option<Ordering> {
    match (left, right) {
        (Value::Text(left), Value::Text(right)) => Some(left.cmp(right)),
        _ => Some(integer(left)?.cmp(&integer(right)?)),
    }
}

fn holds(left: &Value, op: &CmpOp, right: &Value) -> Option<bool> {
    match op {
        // A call's tuple is read as a list, and the two are never equal.
        CmpOp::Eq | CmpOp::NotEq
            if matches!(
                (left, right),
                (
                    Value::List(_) | Value::Tuple(_),
                    Value::List(_) | Value::Tuple(_)
                )
            ) =>
        {
            None
        }
        CmpOp::Eq => equal(left, right),
        CmpOp::NotEq => equal(left, right).map(|same| !same),
        CmpOp::Lt => order(left, right).map(Ordering::is_lt),
        CmpOp::LtE => order(left, right).map(Ordering::is_le),
        CmpOp::Gt => order(left, right).map(Ordering::is_gt),
        CmpOp::GtE => order(left, right).map(Ordering::is_ge),
        CmpOp::Is | CmpOp::IsNot => {
            // Identity is certain only against `None`.
            let same = match (left, right) {
                (Value::None, Value::None) => true,
                (Value::None, _) | (_, Value::None) => false,
                _ => return None,
            };
            Some(same == matches!(op, CmpOp::Is))
        }
        CmpOp::In | CmpOp::NotIn => {
            let held = match (left, right) {
                (Value::Text(part), Value::Text(whole)) => whole.contains(part.as_str()),
                (left, Value::List(items) | Value::Tuple(items)) => items
                    .iter()
                    .map(|item| equal(left, item))
                    .collect::<Option<Vec<_>>>()?
                    .into_iter()
                    .any(|same| same),
                _ => return None,
            };
            Some(held == matches!(op, CmpOp::In))
        }
    }
}

#[cfg(test)]
mod tests;
