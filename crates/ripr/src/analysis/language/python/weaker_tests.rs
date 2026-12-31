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
//!   passes (`is not None`, `isinstance`), or in an `assert` that comes out
//!   alike for the old and for the new result.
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
    fn values(&self, expr: &Expr) -> Option<(Value, Value)> {
        let (results, Expr::Call(call)) = (self.results?, expr) else {
            return None;
        };
        // A forwarder's arguments bind under its own names.
        if self.method || !self.is_call(expr) {
            return None;
        }
        let mut bound: Vec<(String, Value)> = Vec::new();
        for (index, argument) in call.args.iter().enumerate() {
            let parameter = self.owner.parameters.get(index)?;
            if parameter.keyword_only {
                return None;
            }
            bound.push((parameter.name.clone(), run(argument, &[])?));
        }
        for keyword in &call.keywords {
            let name = keyword.arg.as_ref()?.to_string();
            bound.push((name, run(&keyword.value, &[])?));
        }
        results(&bound)
    }

    fn noticed_in(&self, body: &[Stmt]) -> bool {
        // `result = total(3)`, then an `assert` on `result`.
        let mut known = Known::new();
        body.iter().any(|statement| match statement {
            Stmt::Expr(alone) if self.is_call(&alone.value) => {
                self.arguments_name(&alone.value) || !self.settled(&alone.value)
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
                match self.values(&assign.value) {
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
            other => {
                let mut touched = false;
                visit_exprs_in_statements(std::slice::from_ref(other), &mut |expr| {
                    touched |= self.touches(expr, &known);
                });
                touched
            }
        })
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

    fn touches(&self, expr: &Expr, known: &Known) -> bool {
        let mut found = self.named_in(expr);
        walk_expr(expr, &mut |part| {
            found |= matches!(part, Expr::Name(name)
                if known.iter().any(|(known, ..)| known == name.id.as_str()));
        });
        found
    }

    /// Whether an `assert` of `test` comes out alike on both versions.
    fn passes_alike(&self, test: &Expr, known: &Known) -> bool {
        if self.any_value_passes(test, known) {
            return true;
        }
        let mut known = known.clone();
        let Some(test) = self.with_names(test, &mut known) else {
            return false;
        };
        let side = |new: bool| run(&test, &bindings(&known, new)).map(|value| value.truthy());
        matches!((side(false), side(true)), (Some(old), Some(new)) if old == new)
    }

    /// Whether `expr` gives a value on both versions. An edited number may raise
    /// on one of them (`10 // (size % 4)`), which any test notices.
    fn settled(&self, expr: &Expr) -> bool {
        self.results.is_none() || matches!(expr, Expr::Name(_)) || self.values(expr).is_some()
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
                    && self.settled(&compare.left)
            }
            Expr::Call(call) => {
                matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "isinstance")
                    && matches!(call.args.as_slice(), [value, kinds]
                        if returned(value) && self.settled(value) && !self.touches(kinds, known))
            }
            _ => false,
        }
    }

    /// `test` with each owner call replaced by a name that `known` gives its
    /// two results.
    fn with_names(&self, test: &Expr, known: &mut Known) -> Option<Expr> {
        if self.is_call(test) {
            let (old, new) = self.values(test)?;
            return Some(named(ast::Ranged::range(test), old, new, known));
        }
        if let Some(member) = one_of(test) {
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

/// `value in (0, 3)` as `value == 0 or value == 3`.
fn one_of(test: &Expr) -> Option<Expr> {
    let Expr::Compare(compare) = test else {
        return None;
    };
    let (
        [CmpOp::In],
        [Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. })],
    ) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    let values = elts.iter().map(|member| {
        Expr::Compare(ast::ExprCompare {
            range: compare.range,
            left: compare.left.clone(),
            ops: vec![CmpOp::Eq],
            comparators: vec![member.clone()],
        })
    });
    Some(Expr::BoolOp(ast::ExprBoolOp {
        range: compare.range,
        op: ast::BoolOp::Or,
        values: values.collect(),
    }))
}
