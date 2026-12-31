//! Whether a test with no strong assertion may notice a change that every
//! strong related call gives the same answer (#23150).
//!
//! The rows of the activation rules (`strong_owner_call_values`) hold the calls
//! of the strong tests. `assert not total(3)` stands in none of them, and stops
//! passing when `size % 3` becomes `size % 4`. Such a test is left out only
//! when it can be shown to pass on both versions:
//!
//! - every input it passes gives both versions the same answer, which the
//!   caller asks of the rule itself; or
//! - each of its calls stands alone, or in a check that any returned value
//!   passes (`is not None`, `isinstance`), or in an `assert`, or a method of
//!   `unittest`, that comes out alike for the old and for the new result. A
//!   loop over `range(5)` or a written list is asked for each of its values.
//!
//! Everything else may notice, and the credit stays.

use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{is_strong, owner_call_names};
use super::constant_arithmetic::run;
use super::module_constants::{visit_exprs_in_statements, walk_expr};
use super::module_value::Value;
use super::related_tests::PythonRelatedCandidate;
use super::sink_alignment::parse_test_function_scope;
use super::test_activation::never_runs;
use super::{PythonOwner, expr_full_name};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, CmpOp, Constant, Expr, Stmt, UnaryOp};

/// What the owner returns on the two versions for one input, when the changed
/// line decides it.
pub(super) type Results<'r> = dyn Fn(&[(String, Value)]) -> Option<(Value, Value)> + 'r;

/// Whether some related test with a weaker assertion may notice the change.
/// `agrees` says that every input of one test gives both versions the same
/// answer.
pub(super) fn may_notice(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    agrees: impl Fn(&PythonRelatedCandidate<'_>) -> bool,
    results: Option<&Results<'_>>,
) -> bool {
    related_candidates.iter().any(|candidate| {
        let test = candidate.test;
        !is_strong(candidate, focus) && never_runs(test).is_none() && {
            let calls = Calls::of(owner, candidate, results);
            calls.spelled_in(&test.body_text)
                && !agrees(candidate)
                && parse_test_function_scope(&test.body_text)
                    .is_none_or(|(_, body)| calls.noticed_in(&body))
        }
    })
}

struct Calls<'c> {
    owner: &'c PythonOwner,
    names: Vec<String>,
    /// Leading parameters the receiver fills.
    method: bool,
    results: Option<&'c Results<'c>>,
}

/// How many values of a loop are asked one by one.
const LOOP_LIMIT: usize = 64;

/// The old and the new value of a name in an `assert`.
type Known = Vec<(String, Value, Value)>;

impl<'c> Calls<'c> {
    fn of(
        owner: &'c PythonOwner,
        candidate: &PythonRelatedCandidate<'_>,
        results: Option<&'c Results<'c>>,
    ) -> Self {
        let method = matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        );
        let mut names = owner_call_names(owner, candidate.test, method);
        if let Some(forwarder) = candidate.forwarder {
            names.extend(forwarder.call_names(candidate.test));
        }
        Self {
            owner,
            names,
            method,
            results,
        }
    }

    fn spelled_in(&self, body: &str) -> bool {
        self.names
            .iter()
            .filter_map(|name| name.rsplit('.').next())
            .any(|name| body.contains(name))
    }

    /// Whether `expr` is a call of the owner itself.
    fn is_call(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else {
            return false;
        };
        if self.method
            && let Expr::Attribute(callee) = call.func.as_ref()
        {
            return callee.attr.as_str() == self.owner.name;
        }
        expr_full_name(&call.func).is_some_and(|name| self.names.contains(&name))
    }

    /// Whether `expr` names the owner anywhere.
    fn named_in(&self, expr: &Expr) -> bool {
        let mut found = false;
        walk_expr(expr, &mut |part| {
            found |= match part {
                Expr::Name(name) => self.names.iter().any(|known| known == name.id.as_str()),
                Expr::Attribute(attribute) => attribute.attr.as_str() == self.owner.name,
                _ => false,
            };
        });
        found
    }

    /// What one owner call returns on the two versions.
    fn values(&self, expr: &Expr, known: &Known) -> Option<(Value, Value)> {
        let (results, Expr::Call(call)) = (self.results?, expr) else {
            return None;
        };
        // A forwarder's arguments bind under its own names.
        if self.method || !self.is_call(expr) {
            return None;
        }
        // The name of a loop has one value on both versions.
        let input = |argument: &Expr| {
            let old = run(argument, &bindings(known, false))?;
            (run(argument, &bindings(known, true))? == old).then_some(old)
        };
        let mut bound: Vec<(String, Value)> = Vec::new();
        for (index, argument) in call.args.iter().enumerate() {
            let parameter = self.owner.parameters.get(index)?;
            if parameter.keyword_only {
                return None;
            }
            bound.push((parameter.name.clone(), input(argument)?));
        }
        for keyword in &call.keywords {
            let name = keyword.arg.as_ref()?.to_string();
            bound.push((name, input(&keyword.value)?));
        }
        results(&bound)
    }

    fn noticed_in(&self, body: &[Stmt]) -> bool {
        self.noticed_with(body, Known::new())
    }

    /// `known` holds `result` of `result = total(3)`, and `n` of a loop.
    fn noticed_with(&self, body: &[Stmt], mut known: Known) -> bool {
        body.iter().any(|statement| match statement {
            Stmt::Expr(alone) if self.is_call(&alone.value) => {
                self.arguments_name(&alone.value) || !self.settled(&alone.value, &known)
            }
            Stmt::Expr(alone) if asserted(&alone.value).is_some() => {
                self.touches(&alone.value, &known)
                    && asserted(&alone.value).is_none_or(|check| !self.passes_alike(&check, &known))
            }
            Stmt::For(each) if each.orelse.is_empty() && only_checks(&each.body) => {
                let (Expr::Name(target), Some(values)) =
                    (each.target.as_ref(), loop_values(&each.iter))
                else {
                    return self.mentions(statement, &mut known);
                };
                known.retain(|(name, ..)| name != target.id.as_str());
                values.into_iter().any(|value| {
                    let mut known = known.clone();
                    known.push((target.id.to_string(), value.clone(), value));
                    self.noticed_with(&each.body, known)
                })
            }
            Stmt::With(with) if is_sub_test(with) && only_checks(&with.body) => {
                self.noticed_with(&with.body, known.clone())
            }
            Stmt::Assert(check) => {
                self.touches(&check.test, &known) && !self.passes_alike(&check.test, &known)
            }
            Stmt::Assign(assign) if self.is_call(&assign.value) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return true;
                };
                if self.arguments_name(&assign.value) {
                    return true;
                }
                known.retain(|(name, ..)| name != target.id.as_str());
                match self.values(&assign.value, &known) {
                    Some((old, new)) => {
                        known.push((target.id.to_string(), old, new));
                        false
                    }
                    None => true,
                }
            }
            // `result = 5` takes the name away from the call.
            Stmt::Assign(assign) if !self.touches(&assign.value, &known) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return true;
                };
                known.retain(|(name, ..)| name != target.id.as_str());
                false
            }
            Stmt::With(with) if self.pins_an_earlier_raise(with) => false,
            other => self.mentions(other, &mut known),
        })
    }

    /// Whether a statement that is not read any further may see the change.
    fn mentions(&self, statement: &Stmt, known: &mut Known) -> bool {
        let mut touched = false;
        visit_exprs_in_statements(std::slice::from_ref(statement), &mut |expr| {
            touched |= self.touches(expr, known);
            // It may give the name another value.
            if let Expr::Name(name) = expr {
                known.retain(|(known, ..)| known != name.id.as_str());
            }
        });
        touched
    }

    /// `with pytest.raises(ValueError): total(-1)`. The edited value makes no
    /// call raise an exception of a kind that arithmetic and the edited calls
    /// never raise, so the block passes on both versions or on neither.
    fn pins_an_earlier_raise(&self, with: &ast::StmtWith) -> bool {
        let ([item], [Stmt::Expr(alone)]) = (with.items.as_slice(), with.body.as_slice()) else {
            return false;
        };
        let Expr::Call(raises) = &item.context_expr else {
            return false;
        };
        let named = raises.args.first().and_then(expr_full_name);
        item.optional_vars.is_none()
            && expr_full_name(&raises.func).is_some_and(|name| {
                matches!(name.rsplit('.').next(), Some("raises" | "assertRaises"))
            })
            && matches!(
                named.as_deref(),
                Some("ValueError" | "TypeError" | "KeyError")
            )
            && self.is_call(&alone.value)
            && !self.arguments_name(&alone.value)
    }

    /// An owner call inside the arguments of another.
    fn arguments_name(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else {
            return true;
        };
        call.args.iter().any(|argument| self.named_in(argument))
            || call
                .keywords
                .iter()
                .any(|keyword| self.named_in(&keyword.value))
    }

    /// Whether `expr` names the owner, or a name that the change moves.
    fn touches(&self, expr: &Expr, known: &Known) -> bool {
        let mut found = self.named_in(expr);
        walk_expr(expr, &mut |part| {
            found |= matches!(part, Expr::Name(name)
                if known
                    .iter()
                    .any(|(known, old, new)| old != new && known == name.id.as_str()));
        });
        found
    }

    /// Whether an `assert` of `test` comes out alike on both versions.
    fn passes_alike(&self, test: &Expr, known: &Known) -> bool {
        if self.any_value_passes(test, known) {
            return true;
        }
        if let Some(alike) = self.every_alike(test, known) {
            return alike;
        }
        let mut known = known.clone();
        let Some(test) = self.with_names(test, &mut known) else {
            return false;
        };
        let side = |new: bool| run(&test, &bindings(&known, new)).map(|value| value.truthy());
        matches!((side(false), side(true)), (Some(old), Some(new)) if old == new)
    }

    /// Whether each value of `all(total(n) >= 0 for n in range(5))` comes out
    /// alike. `None` for any other check.
    fn every_alike(&self, test: &Expr, known: &Known) -> Option<bool> {
        let Expr::Call(call) = test else {
            return None;
        };
        let ([argument], []) = (call.args.as_slice(), call.keywords.as_slice()) else {
            return None;
        };
        if !matches!(call.func.as_ref(), Expr::Name(name) if matches!(name.id.as_str(), "all" | "any"))
        {
            return None;
        }
        let (each, generators) = match argument {
            Expr::GeneratorExp(made) => (&made.elt, &made.generators),
            Expr::ListComp(made) => (&made.elt, &made.generators),
            _ => return None,
        };
        let [generator] = generators.as_slice() else {
            return None;
        };
        let Expr::Name(target) = &generator.target else {
            return None;
        };
        if generator.is_async || !generator.ifs.is_empty() {
            return None;
        }
        Some(loop_values(&generator.iter)?.into_iter().all(|value| {
            let mut known = known.clone();
            known.retain(|(name, ..)| name != target.id.as_str());
            known.push((target.id.to_string(), value.clone(), value));
            self.passes_alike(each, &known)
        }))
    }

    /// Whether `expr` gives a value on both versions. An edited number may raise
    /// on one of them (`10 // (size % 4)`), which any test notices.
    fn settled(&self, expr: &Expr, known: &Known) -> bool {
        self.results.is_none()
            || matches!(expr, Expr::Name(_))
            || self.values(expr, known).is_some()
    }

    /// `total(3) is not None`, `isinstance(total(3), int)`.
    fn any_value_passes(&self, test: &Expr, known: &Known) -> bool {
        let returned = |expr: &Expr| {
            (self.is_call(expr) && !self.arguments_name(expr))
                || matches!(expr, Expr::Name(name)
                    if known.iter().any(|(known, ..)| known == name.id.as_str()))
        };
        match test {
            Expr::Compare(compare) => {
                matches!(compare.ops.as_slice(), [CmpOp::IsNot])
                    && matches!(compare.comparators.as_slice(),
                        [Expr::Constant(none)] if matches!(none.value, Constant::None))
                    && returned(&compare.left)
                    && self.settled(&compare.left, known)
            }
            Expr::Call(call) => {
                matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "isinstance")
                    && matches!(call.args.as_slice(), [value, kinds]
                        if returned(value) && self.settled(value, known) && !self.touches(kinds, known))
            }
            _ => false,
        }
    }

    /// `test` with each owner call replaced by a name that `known` gives its
    /// two results.
    fn with_names(&self, test: &Expr, known: &mut Known) -> Option<Expr> {
        if self.is_call(test) {
            let (old, new) = self.values(test, known)?;
            return Some(named(ast::Ranged::range(test), old, new, known));
        }
        if let Some(member) = one_of(test, known) {
            return self.with_names(&member, known);
        }
        if let Expr::Call(call) = test {
            return self.with_size(call, known);
        }
        let mut test = test.clone();
        match &mut test {
            Expr::Constant(_) | Expr::Name(_) => {}
            Expr::UnaryOp(unary) if !matches!(unary.op, UnaryOp::Invert) => {
                *unary.operand = self.with_names(&unary.operand, known)?;
            }
            Expr::BinOp(binary) => {
                *binary.left = self.with_names(&binary.left, known)?;
                *binary.right = self.with_names(&binary.right, known)?;
            }
            Expr::BoolOp(both) => {
                for value in &mut both.values {
                    *value = self.with_names(value, known)?;
                }
            }
            Expr::Compare(compare) => {
                *compare.left = self.with_names(&compare.left, known)?;
                for value in &mut compare.comparators {
                    *value = self.with_names(value, known)?;
                }
            }
            _ => return None,
        }
        Some(test)
    }

    /// `abs(total(3))`, as a name for its two results.
    fn with_size(&self, call: &ast::ExprCall, known: &mut Known) -> Option<Expr> {
        let ([argument], []) = (call.args.as_slice(), call.keywords.as_slice()) else {
            return None;
        };
        if !matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "abs") {
            return None;
        }
        let argument = self.with_names(argument, known)?;
        let size = |new: bool| match run(&argument, &bindings(known, new))? {
            Value::Int(value) => value.checked_abs().map(Value::Int),
            Value::Float(value) => Some(Value::Float(value.abs())),
            _ => None,
        };
        let (old, new) = (size(false)?, size(true)?);
        Some(named(ast::Ranged::range(call), old, new, known))
    }
}

/// What each name of `known` holds on one of the two versions.
fn bindings(known: &Known, new: bool) -> Vec<(String, Value)> {
    known
        .iter()
        .map(|(name, old, now)| (name.clone(), if new { now } else { old }.clone()))
        .collect()
}

/// A name for two results, which no Python name can shadow.
fn named(
    range: rustpython_parser::text_size::TextRange,
    old: Value,
    new: Value,
    known: &mut Known,
) -> Expr {
    let name = format!("<call {}>", known.len());
    known.push((name.clone(), old, new));
    Expr::Name(ast::ExprName {
        range,
        id: ast::Identifier::new(name),
        ctx: ast::ExprContext::Load,
    })
}

/// `value in (0, 3)` as `value == 0 or value == 3`, and the same for `range(4)`.
fn one_of(test: &Expr, known: &mut Known) -> Option<Expr> {
    let Expr::Compare(compare) = test else {
        return None;
    };
    let ([CmpOp::In], [members]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    let members = match members {
        Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
            elts.clone()
        }
        _ => loop_values(members)?
            .into_iter()
            .map(|value| named(compare.range, value.clone(), value, known))
            .collect(),
    };
    let values = members.into_iter().map(|member| {
        Expr::Compare(ast::ExprCompare {
            range: compare.range,
            left: compare.left.clone(),
            ops: vec![CmpOp::Eq],
            comparators: vec![member],
        })
    });
    Some(Expr::BoolOp(ast::ExprBoolOp {
        range: compare.range,
        op: ast::BoolOp::Or,
        values: values.collect(),
    }))
}

/// The values of a written list or tuple, or of `range(..)` of numbers.
fn loop_values(iterated: &Expr) -> Option<Vec<Value>> {
    let call = match iterated {
        Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
            return (elts.len() <= LOOP_LIMIT)
                .then(|| elts.iter().map(|value| run(value, &[])).collect())?;
        }
        Expr::Call(call) if call.keywords.is_empty() => call,
        _ => return None,
    };
    if !matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "range") {
        return None;
    }
    let mut numbers = Vec::new();
    for argument in &call.args {
        let Value::Int(number) = run(argument, &[])? else {
            return None;
        };
        numbers.push(number);
    }
    let (start, stop, step) = match numbers.as_slice() {
        [stop] => (0, *stop, 1),
        [start, stop] => (*start, *stop, 1),
        [start, stop, step] if *step != 0 => (*start, *stop, *step),
        _ => return None,
    };
    let mut values = Vec::new();
    let mut next = start;
    while if step > 0 { next < stop } else { next > stop } {
        if values.len() == LOOP_LIMIT {
            return None;
        }
        values.push(Value::Int(next));
        next = next.checked_add(step)?;
    }
    Some(values)
}

/// Whether the statements only check and call: none gives a name a value or
/// leaves a loop.
fn only_checks(body: &[Stmt]) -> bool {
    body.iter().all(|statement| match statement {
        Stmt::Assert(_) | Stmt::Expr(_) | Stmt::Pass(_) => true,
        Stmt::With(with) => is_sub_test(with) && only_checks(&with.body),
        _ => false,
    })
}

/// `with self.subTest(n=n):`
fn is_sub_test(with: &ast::StmtWith) -> bool {
    matches!(with.items.as_slice(), [item] if item.optional_vars.is_none()
        && matches!(&item.context_expr, Expr::Call(call)
            if expr_full_name(&call.func).as_deref() == Some("self.subTest")
                && call.args.iter().chain(call.keywords.iter().map(|keyword| &keyword.value))
                    .all(|argument| matches!(argument, Expr::Name(_) | Expr::Constant(_)))))
}

/// What a method of `unittest` asks, as the condition of an `assert`:
/// `self.assertLess(a, b)` is `a < b`. A message after it is left out.
pub(super) fn asserted(expr: &Expr) -> Option<Expr> {
    let Expr::Call(call) = expr else {
        return None;
    };
    if !call.keywords.is_empty() {
        return None;
    }
    let name = expr_full_name(&call.func)?;
    let method = name.strip_prefix("self.")?;
    let first = call.args.first()?;
    let compare = |op: CmpOp, right: &Expr| {
        Expr::Compare(ast::ExprCompare {
            range: call.range,
            left: Box::new(first.clone()),
            ops: vec![op],
            comparators: vec![right.clone()],
        })
    };
    let none = Expr::Constant(ast::ExprConstant {
        range: call.range,
        value: Constant::None,
        kind: None,
    });
    match (method, call.args.as_slice()) {
        ("assertTrue" | "assertFalse", [condition, ..]) => Some(condition.clone()),
        ("assertIsNone", [_, ..]) => Some(compare(CmpOp::Is, &none)),
        ("assertIsNotNone", [_, ..]) => Some(compare(CmpOp::IsNot, &none)),
        ("assertEqual", [_, right, ..]) => Some(compare(CmpOp::Eq, right)),
        ("assertNotEqual", [_, right, ..]) => Some(compare(CmpOp::NotEq, right)),
        ("assertGreater", [_, right, ..]) => Some(compare(CmpOp::Gt, right)),
        ("assertGreaterEqual", [_, right, ..]) => Some(compare(CmpOp::GtE, right)),
        ("assertLess", [_, right, ..]) => Some(compare(CmpOp::Lt, right)),
        ("assertLessEqual", [_, right, ..]) => Some(compare(CmpOp::LtE, right)),
        ("assertIn", [_, right, ..]) => Some(compare(CmpOp::In, right)),
        ("assertNotIn", [_, right, ..]) => Some(compare(CmpOp::NotIn, right)),
        ("assertIsInstance", [_, _]) => {
            let mut call = call.clone();
            call.func = Box::new(Expr::Name(ast::ExprName {
                range: call.range,
                id: ast::Identifier::new("isinstance"),
                ctx: ast::ExprContext::Load,
            }));
            Some(Expr::Call(call))
        }
        _ => None,
    }
}
