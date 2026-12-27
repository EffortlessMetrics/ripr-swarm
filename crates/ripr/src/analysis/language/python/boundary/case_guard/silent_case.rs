//! #21693: the parametrize cases that make a call and assert nothing.
//!
//! ```python
//! @pytest.mark.parametrize("run, total, fee", [(False, 100, 0), (True, 101, 1)])
//! def test_fee(run, total, fee):
//!     got = shipping_fee(total)
//!     if run:
//!         assert got == fee
//! ```
//!
//! The case `(False, 100, 0)` runs the owner at 100 and passes whatever it
//! returns. Such a case is no boundary input, under two conditions, and any
//! doubt about either keeps its credit:
//!
//! - every statement the case runs in the test is one this module reads as
//!   observing nothing: a plain assignment, the owner call itself, an `if`
//!   whose condition the case settles, `pass`, `return`, `pytest.skip`. An
//!   assertion, a `with`, a loop, a `try` or any other call may observe;
//! - no statement of the owner can raise for the values the call binds, and
//!   none writes outside the owner's locals: an error on the new arm fails the
//!   test without an assertion, and a write may be seen by a later case.

use super::super::super::module_constants::{
    ModuleBindingFacts, PythonModuleConstant, visit_exprs_in_statements, visit_statements,
};
use super::super::super::{PythonFramework, PythonOwner, PythonTest, expr_full_name};
use super::super::CallRow;
use super::super::guarded_rebinding::owner_function;
use super::{
    CallGuards, Condition, Value, keeps_builtin_len, literal_locals, scalar,
    takes_cases_as_written, test_statements,
};
use crate::analysis::language::python::approx_band::parse_expression;
use crate::analysis::language::python::source_facts::parse_module_result;
use rustpython_parser::ast::{self, CmpOp, Constant, Expr, Mod, Operator, Ranged, Stmt};
use std::collections::BTreeMap;

/// The owner's module, for a caller that has its text.
#[derive(Clone, Copy)]
pub(in super::super) struct OwnerText<'a> {
    pub(in super::super) owner: &'a PythonOwner,
    pub(in super::super) source: &'a str,
    pub(in super::super) constants: &'a [PythonModuleConstant],
}

/// One owner call of a test some of whose cases may assert nothing.
pub(in super::super) struct SilentCases<'a> {
    body: Vec<Stmt>,
    guards: CallGuards,
    unittest: bool,
    /// The test's text, and how far the offsets of `body` sit past it.
    text: &'a str,
    shift: usize,
    /// The callee as the test spells it (`lib.fee`, `Cart().total`).
    callee: &'a str,
    owner_text: OwnerText<'a>,
    module: Vec<Stmt>,
}

impl<'a> SilentCases<'a> {
    /// `callee_end` is the byte offset in the test's text just past the
    /// callee of the owner call.
    pub(in super::super) fn read(
        test: &'a PythonTest,
        callee_end: usize,
        owner_text: OwnerText<'a>,
    ) -> Option<Self> {
        let text = test.body_text.as_str();
        if !super::mentions_identifier(text, "if")
            || !takes_cases_as_written(test)
            || test
                .assertions
                .iter()
                .any(|assertion| assertion.source_range.is_none())
        {
            return None;
        }
        let (body, shift) = test_statements(test)?;
        let mut conditions = Vec::new();
        visit_statements(&body, &mut |stmt| {
            if let Stmt::If(branch) = stmt {
                conditions.push(Condition::new(&branch.test, true));
            }
        });
        let mut callee = None;
        visit_exprs_in_statements(&body, &mut |expr| {
            if let Expr::Call(call) = expr
                && usize::from(call.func.range().end()) == callee_end + shift
            {
                callee = spelled(text, shift, &call.func);
            }
        });
        let Ok(Mod::Module(module)) =
            parse_module_result(&owner_text.owner.file, owner_text.source)
        else {
            return None;
        };
        Some(Self {
            guards: CallGuards {
                locals: literal_locals(&body, &conditions, text, shift),
                builtin_len: keeps_builtin_len(test),
                conditions,
            },
            unittest: test.framework == PythonFramework::Unittest,
            body,
            text,
            shift,
            callee: callee?,
            owner_text,
            module: module.body,
        })
    }

    /// Whether this case makes the call of `row` and certainly passes
    /// whatever the owner's changed comparison answers.
    pub(in super::super) fn passes_unread(
        &self,
        case: &BTreeMap<String, String>,
        row: &CallRow,
    ) -> bool {
        self.quiet(&self.body, case).is_some() && self.owner_stays_quiet(row).is_some()
    }

    /// Whether the block leaves the test, once every statement the case runs
    /// in it is known to observe nothing. `None` when one may observe.
    fn quiet(&self, block: &[Stmt], case: &BTreeMap<String, String>) -> Option<bool> {
        for stmt in block {
            match stmt {
                Stmt::Pass(_) => {}
                Stmt::Return(leave) if leave.value.is_none() => return Some(true),
                Stmt::Expr(expr) => {
                    if is_skip(&expr.value, self.unittest) {
                        return Some(true);
                    }
                    self.plain(&expr.value).then_some(())?;
                }
                Stmt::Assign(assign) => {
                    let names = assign
                        .targets
                        .iter()
                        .all(|target| matches!(target, Expr::Name(_)));
                    (names && self.plain(&assign.value)).then_some(())?;
                }
                Stmt::If(branch) => {
                    let arm = if self.guards.truth(&branch.test, case)? {
                        &branch.body
                    } else {
                        &branch.orelse
                    };
                    if self.quiet(arm, case)? {
                        return Some(true);
                    }
                }
                _ => return None,
            }
        }
        Some(false)
    }

    /// An expression of the test that observes nothing about the owner's
    /// result.
    fn plain(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Constant(_) | Expr::Name(_) => true,
            Expr::UnaryOp(_) => scalar(expr).is_some(),
            Expr::List(list) => list.elts.iter().all(|item| self.plain(item)),
            Expr::Tuple(tuple) => tuple.elts.iter().all(|item| self.plain(item)),
            Expr::Await(awaited) => self.plain(&awaited.value),
            // `ok = fee(total) == expected`, read only by a later assertion.
            Expr::Compare(compare) => {
                compare
                    .ops
                    .iter()
                    .all(|op| matches!(op, CmpOp::Eq | CmpOp::NotEq | CmpOp::Is | CmpOp::IsNot))
                    && self.plain(&compare.left)
                    && compare.comparators.iter().all(|item| self.plain(item))
            }
            Expr::Call(call) => {
                self.builds_owner_class(expr)
                    || (spelled(self.text, self.shift, &call.func) == Some(self.callee)
                        && self.plain_callee(&call.func)
                        && call.args.iter().all(|argument| match argument {
                            // The row spells out what `*row` holds (#20516).
                            Expr::Starred(list) => matches!(*list.value, Expr::Name(_)),
                            _ => self.plain(argument),
                        })
                        && call
                            .keywords
                            .iter()
                            .all(|keyword| keyword.arg.is_some() && self.plain(&keyword.value)))
            }
            _ => false,
        }
    }

    fn plain_callee(&self, func: &Expr) -> bool {
        expr_full_name(func).is_some()
            || matches!(func, Expr::Attribute(method) if self.builds_owner_class(&method.value))
    }

    /// `Cart()`: the owner's class built from nothing, so before any input.
    fn builds_owner_class(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else {
            return false;
        };
        let class = self.owner_text.owner.class_path.rsplit('.').next();
        call.args.is_empty()
            && call.keywords.is_empty()
            && class.is_some_and(|class| {
                !class.is_empty()
                    && expr_full_name(&call.func)
                        .is_some_and(|name| name.rsplit('.').next() == Some(class))
            })
    }

    /// `Some` when no statement of the owner can raise for the values `row`
    /// binds, or reach anything but the owner's own locals.
    fn owner_stays_quiet(&self, row: &CallRow) -> Option<()> {
        let OwnerText {
            owner,
            source,
            constants,
        } = self.owner_text;
        let function = owner_function(&self.module, source, owner)?;
        let transparent = |decorator: &Expr| matches!(decorator, Expr::Name(name) if matches!(name.id.as_str(), "staticmethod" | "classmethod"));
        function
            .decorator_list
            .iter()
            .all(transparent)
            .then_some(())?;
        let mut names = BTreeMap::new();
        for constant in constants {
            names.insert(constant.name.clone(), kind_of_literal(&constant.value));
        }
        for parameter in &owner.parameters {
            let kind = match row.bindings.get(&parameter.name) {
                Some(binding) => kind_of_literal(&binding.value),
                None if row.lengths.contains_key(&parameter.name) => Kind::Items,
                None => Kind::Opaque,
            };
            names.insert(parameter.name.clone(), kind);
        }
        let reader = OwnerReader {
            module: ModuleBindingFacts::of(source, &self.module),
        };
        reader.block(&function.body, &mut names).map(|_| ())
    }
}

/// The source text of `expr` in the test.
fn spelled<'t>(text: &'t str, shift: usize, expr: &Expr) -> Option<&'t str> {
    let start = usize::from(expr.range().start()).checked_sub(shift)?;
    let end = usize::from(expr.range().end()).checked_sub(shift)?;
    text.get(start..end)
}

fn is_skip(expr: &Expr, unittest: bool) -> bool {
    matches!(expr, Expr::Call(call)
        if expr_full_name(&call.func).is_some_and(|name| {
            name == "pytest.skip" || (unittest && name == "self.skipTest")
        }) && call.args.iter().all(|argument| matches!(argument, Expr::Constant(_)))
            && call.keywords.iter().all(|keyword| matches!(keyword.value, Expr::Constant(_))))
}

/// What is known of a value: enough to say which operations accept it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// An int, a float or a bool.
    Number,
    Text,
    None,
    /// A list, tuple or dict display.
    Items,
    /// Bound, to anything.
    Opaque,
}

fn kind_of_literal(text: &str) -> Kind {
    match parse_expression(text).as_ref().and_then(scalar) {
        Some(Value::Bool(_) | Value::Int(_) | Value::Float(_)) => Kind::Number,
        Some(Value::Str(_)) => Kind::Text,
        Some(Value::None) => Kind::None,
        Some(Value::Items(_)) | None => Kind::Opaque,
    }
}

type Names = BTreeMap<String, Kind>;

/// Reads an owner body in which nothing can raise. `None` is any doubt.
struct OwnerReader {
    module: ModuleBindingFacts,
}

impl OwnerReader {
    /// Whether the block always returns; `names` then holds what it binds.
    fn block(&self, block: &[Stmt], names: &mut Names) -> Option<bool> {
        for stmt in block {
            match stmt {
                Stmt::Pass(_) => {}
                Stmt::Expr(expr) => {
                    matches!(expr.value.as_ref(), Expr::Constant(_)).then_some(())?;
                }
                Stmt::Return(leave) => {
                    if let Some(value) = &leave.value {
                        self.kind(value, names)?;
                    }
                    return Some(true);
                }
                Stmt::Assign(assign) => {
                    let kind = self.kind(&assign.value, names)?;
                    for target in &assign.targets {
                        let Expr::Name(target) = target else {
                            return None;
                        };
                        names.insert(target.id.to_string(), kind);
                    }
                }
                Stmt::AugAssign(assign) => {
                    let Expr::Name(target) = assign.target.as_ref() else {
                        return None;
                    };
                    let left = *names.get(target.id.as_str())?;
                    let kind = self.arithmetic(left, &assign.op, &assign.value, names)?;
                    names.insert(target.id.to_string(), kind);
                }
                Stmt::If(branch) => {
                    self.decidable(&branch.test, names)?;
                    let mut otherwise = names.clone();
                    let body_returns = self.block(&branch.body, names)?;
                    let else_returns = self.block(&branch.orelse, &mut otherwise)?;
                    match (body_returns, else_returns) {
                        (true, true) => return Some(true),
                        (true, false) => *names = otherwise,
                        (false, true) => {}
                        (false, false) => {
                            // A name only one arm binds may be unbound.
                            names.retain(|name, _| otherwise.contains_key(name));
                            for (name, kind) in names.iter_mut() {
                                if otherwise.get(name) != Some(kind) {
                                    *kind = Kind::Opaque;
                                }
                            }
                        }
                    }
                }
                _ => return None,
            }
        }
        Some(false)
    }

    /// An expression whose truth can be taken.
    fn decidable(&self, expr: &Expr, names: &Names) -> Option<()> {
        (self.kind(expr, names)? != Kind::Opaque).then_some(())
    }

    fn kind(&self, expr: &Expr, names: &Names) -> Option<Kind> {
        match expr {
            Expr::Constant(constant) => Some(match &constant.value {
                Constant::Bool(_) | Constant::Int(_) | Constant::Float(_) => Kind::Number,
                Constant::Str(_) => Kind::Text,
                Constant::None => Kind::None,
                _ => Kind::Opaque,
            }),
            Expr::Name(name) => names.get(name.id.as_str()).copied(),
            Expr::UnaryOp(unary) => {
                let operand = self.kind(&unary.operand, names)?;
                match unary.op {
                    ast::UnaryOp::Not => operand != Kind::Opaque,
                    ast::UnaryOp::USub | ast::UnaryOp::UAdd => operand == Kind::Number,
                    ast::UnaryOp::Invert => false,
                }
                .then_some(Kind::Number)
            }
            Expr::BinOp(operation) => {
                let left = self.kind(&operation.left, names)?;
                self.arithmetic(left, &operation.op, &operation.right, names)
            }
            Expr::BoolOp(operation) => {
                let mut kinds = Vec::new();
                for value in &operation.values {
                    self.decidable(value, names)?;
                    kinds.push(self.kind(value, names)?);
                }
                let first = *kinds.first()?;
                Some(if kinds.iter().all(|kind| *kind == first) {
                    first
                } else {
                    Kind::Opaque
                })
            }
            Expr::IfExp(choice) => {
                self.decidable(&choice.test, names)?;
                let body = self.kind(&choice.body, names)?;
                let otherwise = self.kind(&choice.orelse, names)?;
                Some(if body == otherwise {
                    body
                } else {
                    Kind::Opaque
                })
            }
            Expr::Compare(compare) => {
                let mut left = &*compare.left;
                for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                    let kinds = (self.kind(left, names)?, self.kind(right, names)?);
                    let accepted = match op {
                        CmpOp::Is | CmpOp::IsNot => true,
                        CmpOp::Eq | CmpOp::NotEq => {
                            kinds.0 != Kind::Opaque && kinds.1 != Kind::Opaque
                        }
                        CmpOp::Lt | CmpOp::LtE | CmpOp::Gt | CmpOp::GtE => matches!(
                            kinds,
                            (Kind::Number, Kind::Number) | (Kind::Text, Kind::Text)
                        ),
                        CmpOp::In | CmpOp::NotIn => {
                            kinds == (Kind::Text, Kind::Text)
                                || (matches!(kinds.0, Kind::Number | Kind::Text | Kind::None)
                                    && literal_items(right))
                        }
                    };
                    accepted.then_some(())?;
                    left = right;
                }
                Some(Kind::Number)
            }
            Expr::List(list) => self.items(&list.elts, names),
            Expr::Tuple(tuple) => self.items(&tuple.elts, names),
            Expr::Dict(dict) => {
                dict.keys
                    .iter()
                    .all(|key| matches!(key, Some(Expr::Constant(_))))
                    .then_some(())?;
                self.items(&dict.values, names)
            }
            Expr::Call(call) => {
                let Expr::Name(function) = call.func.as_ref() else {
                    return None;
                };
                let function = function.id.as_str();
                (call.keywords.is_empty()
                    && !names.contains_key(function)
                    && self.module.unbound(function))
                .then_some(())?;
                let kinds = call
                    .args
                    .iter()
                    .map(|argument| self.kind(argument, names))
                    .collect::<Option<Vec<_>>>()?;
                match (function, kinds.as_slice()) {
                    ("abs" | "round", [Kind::Number]) => Some(Kind::Number),
                    ("min" | "max", [_, _, ..])
                        if kinds.iter().all(|kind| *kind == Kind::Number) =>
                    {
                        Some(Kind::Number)
                    }
                    ("len", [Kind::Text | Kind::Items]) => Some(Kind::Number),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn items(&self, items: &[Expr], names: &Names) -> Option<Kind> {
        items
            .iter()
            .all(|item| self.kind(item, names).is_some())
            .then_some(Kind::Items)
    }

    fn arithmetic(&self, left: Kind, op: &Operator, right: &Expr, names: &Names) -> Option<Kind> {
        let kinds = (left, self.kind(right, names)?);
        match op {
            Operator::Add if kinds == (Kind::Text, Kind::Text) => Some(Kind::Text),
            Operator::Add | Operator::Sub | Operator::Mult => {
                (kinds == (Kind::Number, Kind::Number)).then_some(Kind::Number)
            }
            Operator::Div | Operator::FloorDiv | Operator::Mod => {
                let divides = scalar(right).is_some_and(|value| value.truth() == Some(true));
                (kinds == (Kind::Number, Kind::Number) && divides).then_some(Kind::Number)
            }
            _ => None,
        }
    }
}

/// A list, tuple or set display of scalar literals.
fn literal_items(expr: &Expr) -> bool {
    let items = match expr {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        _ => return false,
    };
    items.iter().all(|item| scalar(item).is_some())
}
