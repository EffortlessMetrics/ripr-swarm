//! #21693: the parametrize cases that skip a call written in the test.
//!
//! A call row stands for an input the test passes to the owner. A case whose
//! own values keep the call from running passes nothing:
//!
//! ```python
//! @pytest.mark.parametrize("run, total, fee", [(False, 100, 0), (True, 101, 1)])
//! def test_fee(run, total, fee):
//!     if run:
//!         assert shipping_fee(total) == fee
//! ```
//!
//! Here no test passes 100. This module collects the conditions one call
//! stands under (an enclosing `if`, `elif`, `else` or `while`, and an earlier
//! `if` of the same block whose body always leaves it) and evaluates them for
//! one case, over the case's literals and the test's own literal locals. Only
//! a condition that is certainly false for the case drops it. A condition the
//! evaluator cannot decide leaves the case, and its credit, alone.

use super::super::approx_band::parse_expression;
use super::super::dead_code::leaves_block;
use super::super::module_constants::{
    body_bound_names, body_rebinds_name, mentions_identifier, visit_exprs_in_statements,
};
use super::super::source_facts::parse_module_result;
use super::super::{PythonFramework, expr_full_name};
use super::PythonTest;
use rustpython_parser::ast::{self, CmpOp, Constant, Expr, Mod, Ranged, Stmt};
use std::cmp::Ordering;
use std::collections::BTreeMap;

mod silent_case;

pub(super) use silent_case::{OwnerText, SilentCases};

/// The conditions that must hold for one call to run.
pub(super) struct CallGuards {
    conditions: Vec<Condition>,
    locals: BTreeMap<String, Value>,
    /// Whether `len` is certainly Python's own in the test.
    builtin_len: bool,
}

struct Condition {
    test: Expr,
    /// The truth the condition needs for the call to run.
    needs: bool,
}

/// A value whose truth and comparisons the evaluator models exactly.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    None,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    /// A list, tuple or dict display with this many items.
    Items(usize),
}

impl CallGuards {
    /// The conditions around the call at byte `offset` of the test's text.
    /// `None` when the call stands under none, or the text does not parse.
    pub(super) fn around(test: &PythonTest, offset: usize) -> Option<Self> {
        let text = test.body_text.as_str();
        if !["if", "while"]
            .iter()
            .any(|word| mentions_identifier(text, word))
            || !takes_cases_as_written(test)
        {
            return None;
        }
        let (body, shift) = test_statements(test)?;
        let mut conditions = Vec::new();
        let unittest = test.framework == PythonFramework::Unittest;
        collect(&body, offset + shift, unittest, &mut conditions);
        if conditions.is_empty() {
            return None;
        }
        Some(Self {
            locals: literal_locals(&body, &conditions, text, shift),
            builtin_len: keeps_builtin_len(test),
            conditions,
        })
    }

    /// Whether these values certainly keep the call from running.
    pub(super) fn rule_out(&self, case: &BTreeMap<String, String>) -> bool {
        self.conditions
            .iter()
            .any(|condition| self.truth(&condition.test, case) == Some(!condition.needs))
    }

    /// Whether every case the test runs keeps the call from running.
    pub(super) fn never_pass(&self, test: &PythonTest) -> bool {
        every_case(test, |case| self.rule_out(case))
    }

    fn truth(&self, expr: &Expr, case: &BTreeMap<String, String>) -> Option<bool> {
        match expr {
            Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => {
                self.truth(&unary.operand, case).map(|truth| !truth)
            }
            Expr::BoolOp(bool_op) => {
                let deciding = matches!(bool_op.op, ast::BoolOp::Or);
                let mut all_known = true;
                for value in &bool_op.values {
                    match self.truth(value, case) {
                        Some(truth) if truth == deciding => return Some(deciding),
                        Some(_) => {}
                        None => all_known = false,
                    }
                }
                all_known.then_some(!deciding)
            }
            Expr::Compare(compare) => {
                let mut left = &*compare.left;
                let mut all_known = true;
                for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                    match self.comparison(left, op, right, case) {
                        Some(false) => return Some(false),
                        Some(true) => {}
                        None => all_known = false,
                    }
                    left = right;
                }
                all_known.then_some(true)
            }
            _ => self.value(expr, case)?.truth(),
        }
    }

    fn comparison(
        &self,
        left: &Expr,
        op: &CmpOp,
        right: &Expr,
        case: &BTreeMap<String, String>,
    ) -> Option<bool> {
        let left = self.value(left, case)?;
        if matches!(op, CmpOp::In | CmpOp::NotIn) {
            let held = self.held_in(&left, right, case)?;
            return Some(held == matches!(op, CmpOp::In));
        }
        let right = self.value(right, case)?;
        match op {
            CmpOp::Eq => left.equals(&right),
            CmpOp::NotEq => left.equals(&right).map(|equal| !equal),
            CmpOp::Is => left.is(&right),
            CmpOp::IsNot => left.is(&right).map(|same| !same),
            CmpOp::Lt => left.order(&right).map(Ordering::is_lt),
            CmpOp::LtE => left.order(&right).map(Ordering::is_le),
            CmpOp::Gt => left.order(&right).map(Ordering::is_gt),
            CmpOp::GtE => left.order(&right).map(Ordering::is_ge),
            CmpOp::In | CmpOp::NotIn => None,
        }
    }

    /// `left in right`, for a written list, tuple or set, or a string.
    fn held_in(&self, left: &Value, right: &Expr, case: &BTreeMap<String, String>) -> Option<bool> {
        let items = match right {
            Expr::List(list) => &list.elts,
            Expr::Tuple(tuple) => &tuple.elts,
            Expr::Set(set) => &set.elts,
            _ => {
                let (Value::Str(part), Value::Str(whole)) = (left, self.value(right, case)?) else {
                    return None;
                };
                return Some(whole.contains(part.as_str()));
            }
        };
        let mut all_known = true;
        for item in items {
            match self.value(item, case).and_then(|item| left.equals(&item)) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => all_known = false,
            }
        }
        all_known.then_some(false)
    }

    fn value(&self, expr: &Expr, case: &BTreeMap<String, String>) -> Option<Value> {
        match expr {
            Expr::Name(name) => {
                if let Some(written) = case.get(name.id.as_str()) {
                    // A case's list is one object that every case of a
                    // stacked decorator shares, so its length is not read.
                    return scalar(&parse_expression(written)?);
                }
                self.locals.get(name.id.as_str()).cloned()
            }
            Expr::Call(call) => {
                let (Expr::Name(function), [argument], []) = (
                    call.func.as_ref(),
                    call.args.as_slice(),
                    call.keywords.as_slice(),
                ) else {
                    return None;
                };
                if function.id.as_str() != "len" || !self.builtin_len {
                    return None;
                }
                let length = match self.value(argument, case)? {
                    Value::Items(length) => length,
                    Value::Str(text) => text.chars().count(),
                    _ => return None,
                };
                i128::try_from(length).ok().map(Value::Int)
            }
            _ => scalar(expr),
        }
    }
}

/// Whether `holds` is true of every case the test runs: its parametrize cases,
/// or the one run of a test without readable cases.
pub(super) fn every_case(
    test: &PythonTest,
    holds: impl Fn(&BTreeMap<String, String>) -> bool,
) -> bool {
    match &test.parametrize {
        Some(parametrize) if !parametrize.cases.is_empty() => parametrize.cases.iter().all(holds),
        _ => holds(&BTreeMap::new()),
    }
}

/// Whether the test's cases reach its body as their decorator writes them. A
/// decorator of the project may call the test with other values.
fn takes_cases_as_written(test: &PythonTest) -> bool {
    test.parametrize.is_none()
        || test
            .decorators
            .iter()
            .all(|decorator| decorator.starts_with("pytest.mark."))
}

fn keeps_builtin_len(test: &PythonTest) -> bool {
    let bindings = &test.constant_rebinding;
    !bindings.opaque
        && !bindings.module_opaque
        && !bindings.rebinds("len")
        && !bindings.module_bound.iter().any(|name| name == "len")
}

/// Whether no case of the test runs any assertion the reader extracted.
pub(super) fn asserts_nothing(test: &PythonTest) -> bool {
    test.assertions.iter().all(|assertion| {
        assertion
            .source_range
            .and_then(|range| CallGuards::around(test, usize::from(range.start())))
            .is_some_and(|guards| guards.never_pass(test))
    })
}

impl Value {
    fn truth(&self) -> Option<bool> {
        Some(match self {
            Self::None => false,
            Self::Bool(value) => *value,
            Self::Int(value) => *value != 0,
            Self::Float(value) => *value != 0.0,
            Self::Str(value) => !value.is_empty(),
            Self::Items(length) => *length > 0,
        })
    }

    /// A Python number, where `True == 1`.
    fn number(&self) -> Option<Number> {
        match self {
            Self::Bool(value) => Some(Number::Int(i128::from(*value))),
            Self::Int(value) => Some(Number::Int(*value)),
            Self::Float(value) => Some(Number::Float(*value)),
            _ => None,
        }
    }

    fn equals(&self, other: &Self) -> Option<bool> {
        match (self, other) {
            (Self::Items(_), _) | (_, Self::Items(_)) => None,
            (Self::None, Self::None) => Some(true),
            (Self::Str(left), Self::Str(right)) => Some(left == right),
            _ => match (self.number(), other.number()) {
                (Some(_), Some(_)) => self.order(other).map(Ordering::is_eq),
                // None, a string and a number are never equal to each other.
                _ => Some(false),
            },
        }
    }

    /// Identity is certain only for the singletons: whether two equal ints or
    /// strings are one object is up to the interpreter.
    fn is(&self, other: &Self) -> Option<bool> {
        match (self, other) {
            (Self::None, Self::None) => Some(true),
            (Self::Bool(left), Self::Bool(right)) => Some(left == right),
            (Self::None | Self::Bool(_), _) | (_, Self::None | Self::Bool(_)) => Some(false),
            _ => None,
        }
    }

    fn order(&self, other: &Self) -> Option<Ordering> {
        if let (Self::Str(left), Self::Str(right)) = (self, other) {
            return Some(left.cmp(right));
        }
        match (self.number()?, other.number()?) {
            (Number::Int(left), Number::Int(right)) => Some(left.cmp(&right)),
            (Number::Float(left), Number::Float(right)) => left.partial_cmp(&right),
            (Number::Int(left), Number::Float(right)) => exact_float(left)?.partial_cmp(&right),
            (Number::Float(left), Number::Int(right)) => left.partial_cmp(&exact_float(right)?),
        }
    }
}

enum Number {
    Int(i128),
    Float(f64),
}

/// The integer as a float, when the conversion does not round.
fn exact_float(value: i128) -> Option<f64> {
    i32::try_from(value).ok().map(f64::from)
}

/// A scalar literal, a sign included.
fn scalar(expr: &Expr) -> Option<Value> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::None => Some(Value::None),
            Constant::Bool(value) => Some(Value::Bool(*value)),
            Constant::Int(value) => value.to_string().parse().ok().map(Value::Int),
            Constant::Float(value) => Some(Value::Float(*value)),
            // The parser reads every lone surrogate as U+FFFD.
            Constant::Str(value) if !value.contains(char::REPLACEMENT_CHARACTER) => {
                Some(Value::Str(value.clone()))
            }
            _ => None,
        },
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub) => {
            match scalar(&unary.operand)? {
                Value::Int(value) => value.checked_neg().map(Value::Int),
                Value::Float(value) => Some(Value::Float(-value)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A list, tuple or dict display that writes every item out.
fn display(expr: &Expr) -> Option<Value> {
    let items = match expr {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        // Two equal keys would make one item, so only the empty dict counts.
        Expr::Dict(dict) if dict.values.is_empty() => return Some(Value::Items(0)),
        _ => return None,
    };
    (!items.iter().any(|item| matches!(item, Expr::Starred(_))))
        .then_some(Value::Items(items.len()))
}

/// The test's statements, and how far their offsets sit past the offsets of
/// `body_text`. The text of a decorated method starts at its first `@`, before
/// lines that keep the class's indentation, so it is read under a header.
fn test_statements(test: &PythonTest) -> Option<(Vec<Stmt>, usize)> {
    let text = test.body_text.as_str();
    let (module, shift) = match parse_module_result(&test.file, text) {
        Ok(module) => (module, 0),
        Err(_) => {
            let definition = text.lines().skip(1).find(|line| {
                let line = line.trim_start();
                line.starts_with("def ") || line.starts_with("async def ")
            })?;
            let indent = &definition[..definition.len() - definition.trim_start().len()];
            let header = format!("if 1:\n{indent}");
            let module = parse_module_result(&test.file, &format!("{header}{text}")).ok()?;
            (module, header.len())
        }
    };
    let Mod::Module(module) = module else {
        return None;
    };
    let mut statement = module.body.into_iter().next()?;
    if shift > 0 {
        let Stmt::If(header) = statement else {
            return None;
        };
        statement = header.body.into_iter().next()?;
    }
    match statement {
        Stmt::FunctionDef(function) => Some((function.body, shift)),
        Stmt::AsyncFunctionDef(function) => Some((function.body, shift)),
        _ => None,
    }
}

/// Collects the conditions on the path to `offset`. A nested function runs
/// when something calls it, so the walk stops at its definition.
fn collect(block: &[Stmt], offset: usize, unittest: bool, out: &mut Vec<Condition>) {
    let holds = |stmts: &[Stmt]| stmts.iter().any(|stmt| range_holds(stmt.range(), offset));
    let Some(index) = block
        .iter()
        .position(|stmt| range_holds(stmt.range(), offset))
    else {
        return;
    };
    for earlier in &block[..index] {
        if let Stmt::If(branch) = earlier {
            if branch.body.iter().any(|stmt| always_leaves(stmt, unittest)) {
                out.push(Condition::new(&branch.test, false));
            }
            if branch
                .orelse
                .iter()
                .any(|stmt| always_leaves(stmt, unittest))
            {
                out.push(Condition::new(&branch.test, true));
            }
        }
    }
    match &block[index] {
        Stmt::If(branch) => {
            if holds(&branch.body) {
                out.push(Condition::new(&branch.test, true));
                collect(&branch.body, offset, unittest, out);
            } else if holds(&branch.orelse) {
                out.push(Condition::new(&branch.test, false));
                collect(&branch.orelse, offset, unittest, out);
            }
        }
        Stmt::While(repeat) => {
            if holds(&repeat.body) {
                out.push(Condition::new(&repeat.test, true));
                collect(&repeat.body, offset, unittest, out);
            } else {
                collect(&repeat.orelse, offset, unittest, out);
            }
        }
        Stmt::For(repeat) => {
            collect(&repeat.body, offset, unittest, out);
            collect(&repeat.orelse, offset, unittest, out);
        }
        Stmt::AsyncFor(repeat) => {
            collect(&repeat.body, offset, unittest, out);
            collect(&repeat.orelse, offset, unittest, out);
        }
        Stmt::With(with) => collect(&with.body, offset, unittest, out),
        Stmt::AsyncWith(with) => collect(&with.body, offset, unittest, out),
        Stmt::Try(attempt) => {
            collect(&attempt.body, offset, unittest, out);
            for ast::ExceptHandler::ExceptHandler(handler) in &attempt.handlers {
                collect(&handler.body, offset, unittest, out);
            }
            collect(&attempt.orelse, offset, unittest, out);
            collect(&attempt.finalbody, offset, unittest, out);
        }
        _ => {}
    }
}

/// Whether nothing after `stmt` in its block runs. `pytest.xfail` returns
/// under `--runxfail`, and `self.skipTest` leaves only a `unittest` case: a
/// pytest class may define a method of that name.
fn always_leaves(stmt: &Stmt, unittest: bool) -> bool {
    let mut settled = leaves_block(stmt);
    if settled {
        visit_exprs_in_statements(std::slice::from_ref(stmt), &mut |expr| {
            if let Expr::Call(call) = expr
                && let Some(name) = expr_full_name(&call.func)
            {
                settled &= match name.as_str() {
                    "pytest.xfail" => false,
                    "self.skipTest" | "self.fail" => unittest,
                    _ => true,
                };
            }
        });
    }
    settled
}

impl Condition {
    fn new(test: &Expr, needs: bool) -> Self {
        Self {
            test: test.clone(),
            needs,
        }
    }

    fn start(&self) -> usize {
        usize::from(self.test.range().start())
    }

    fn end(&self) -> usize {
        usize::from(self.test.range().end())
    }
}

fn range_holds(range: rustpython_parser::text_size::TextRange, offset: usize) -> bool {
    (usize::from(range.start())..usize::from(range.end())).contains(&offset)
}

/// The locals the test binds once, at its top level and before the first
/// condition, to a literal.
fn literal_locals(
    body: &[Stmt],
    conditions: &[Condition],
    text: &str,
    shift: usize,
) -> BTreeMap<String, Value> {
    let mut locals = BTreeMap::new();
    let first = conditions.iter().map(Condition::start).min();
    let (Some(first), Some(_)) = (first, body_bound_names(body)) else {
        return locals;
    };
    // A loop runs what follows a condition before the condition's next turn.
    let read_until = if ["for", "while"]
        .iter()
        .any(|word| mentions_identifier(text, word))
    {
        text.len()
    } else {
        let last = conditions.iter().map(Condition::end).max();
        last.unwrap_or_default().saturating_sub(shift)
    };
    for stmt in body {
        let end = usize::from(stmt.range().end());
        if end > first {
            break;
        }
        let Stmt::Assign(assign) = stmt else {
            continue;
        };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            continue;
        };
        let name = target.id.as_str();
        if body_rebinds_name(body, name) {
            continue;
        }
        let value = scalar(&assign.value).or_else(|| {
            display(&assign.value).filter(|_| {
                text.get(end.saturating_sub(shift)..read_until)
                    .is_some_and(|rest| only_measured(rest, name))
            })
        });
        if let Some(value) = value {
            locals.insert(name.to_string(), value);
        }
    }
    locals
}

/// Whether `text` names the display `name` only to measure it: anything else
/// (`items.append(1)`, `strlen(items)`) may change how many items it holds.
fn only_measured(text: &str, name: &str) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mentions = text
        .split(|ch: char| !word(ch))
        .filter(|found| *found == name)
        .count();
    let measured = text
        .match_indices(&format!("len({name})"))
        .filter(|(start, _)| {
            !text[..*start]
                .trim_end()
                .ends_with(|before: char| word(before) || before == '.')
                || ends_with_keyword(&text[..*start])
        })
        .count();
    mentions == measured
}

/// Whether `text` ends in a word that may stand before an expression, so what
/// follows is `if len(items)` and not `strlen(items)`.
fn ends_with_keyword(text: &str) -> bool {
    text.ends_with(char::is_whitespace)
        && text.split_whitespace().next_back().is_some_and(|last| {
            matches!(
                last,
                "and" | "assert" | "elif" | "if" | "in" | "is" | "not" | "or" | "return" | "while"
            )
        })
}

#[cfg(test)]
mod tests;
