//! The moved end of a range check (`0 <= v < 10` -> `0 <= v <= 10`), #21999.
//!
//! A chain is the conjunction of its links, and so is `0 <= v and v < 10`.
//! When one link changes between the inclusive and the exclusive form of the
//! same order, the two versions differ on exactly the inputs where that link's
//! operands are equal and every other link holds. A strong call there gives
//! the whole condition two different results, like a call on the boundary of a
//! lone comparison.
//!
//! This reading only places a call on the moved end. When no call is shown to
//! sit there, the caller keeps the answer it had: with several comparisons on
//! the line, which one a call misses is not established.

use super::guarded_rebinding::owner_function;
use super::{
    CallRow, bool_as_decimal, canonical_decimal, is_simple_operand, literals_equal,
    predicate_condition, python_string_literal_value, resolve_gate_operand,
};
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::approx_band::parse_expression;
use crate::analysis::language::python::connective_swap::compare;
use crate::analysis::language::python::module_constants::{
    PythonModuleConstant, body_bound_names, visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::module_value::names_stdlib_module;
use crate::analysis::language::python::related_tests::text_binds_name;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::text_for_range;
use crate::analysis::language::python::truthiness_swap::strip_trailing_comment;
use rustpython_parser::ast::{
    BoolOp, CmpOp, Constant, Expr, ExprContext, Mod, Ranged, Stmt, UnaryOp,
};
use std::collections::BTreeSet;
use std::path::Path;

/// Largest magnitude below which `float(n)` is `n` for every integer.
const EXACT_FLOAT: u128 = 1 << 53;

#[derive(Clone, Debug, PartialEq)]
struct Link {
    left: String,
    operator: &'static str,
    right: String,
}

/// Two versions of a condition that differ in the inclusivity of one link.
pub(super) struct MovedEnd {
    moved: Link,
    others: Vec<Link>,
}

impl MovedEnd {
    /// `None` unless the line around the condition, the operands and every
    /// other operator are the same in both versions. An `elif` is not read: an
    /// earlier branch may have taken the call.
    pub(super) fn read(old_line: &str, new_line: &str) -> Option<Self> {
        if new_line.trim_start().starts_with("elif") {
            return None;
        }
        let (old_line, new_line) = (
            strip_trailing_comment(old_line),
            strip_trailing_comment(new_line),
        );
        let (old_condition, new_condition) =
            (predicate_condition(old_line), predicate_condition(new_line));
        let around = |line: &str, condition: &str| {
            line.split_once(condition)
                .map(|(before, after)| (before.to_owned(), after.to_owned()))
        };
        if around(old_line, &old_condition)? != around(new_line, &new_condition)? {
            return None;
        }
        let (old_negated, old) = links(&old_condition)?;
        let (negated, new) = links(&new_condition)?;
        if old_negated != negated || old.len() != new.len() || new.len() < 2 {
            return None;
        }
        let mut moved = None;
        let mut others = Vec::new();
        for (old, new) in old.into_iter().zip(new) {
            if old == new {
                others.push(new);
                continue;
            }
            let same_order = matches!(
                (old.operator, new.operator),
                ("<", "<=") | ("<=", "<") | (">", ">=") | (">=", ">")
            );
            if !same_order || old.left != new.left || old.right != new.right {
                return None;
            }
            if moved.replace(new).is_some() {
                return None;
            }
        }
        Some(Self {
            moved: moved?,
            others,
        })
    }

    /// The operands that must be equal.
    pub(super) fn operands(&self) -> (String, String) {
        (self.moved.left.clone(), self.moved.right.clone())
    }

    /// Every operand beside the one it is compared with.
    pub(super) fn operand_pairs(&self) -> impl Iterator<Item = (&String, &String)> {
        self.others
            .iter()
            .chain(std::iter::once(&self.moved))
            .flat_map(|link| [(&link.left, &link.right), (&link.right, &link.left)])
    }

    /// Whether the call in `row` gives the two versions different results.
    /// `coerced` names the parameters whose only rebinding is
    /// [`integer_kept_by_rebinding`]: those must be passed an integer.
    pub(super) fn placed_by(
        &self,
        row: &CallRow,
        constants: &[PythonModuleConstant],
        coerced: &[String],
    ) -> bool {
        let value = |operand: &str| {
            let value = resolve_gate_operand(operand, row, constants)?;
            let kept = !coerced.iter().any(|name| name == operand)
                || value
                    .parse::<i128>()
                    .is_ok_and(|number| number.unsigned_abs() <= EXACT_FLOAT);
            kept.then_some(value)
        };
        let equal = value(&self.moved.left)
            .zip(value(&self.moved.right))
            .is_some_and(|(left, right)| {
                has_an_order(&left)
                    && has_an_order(&right)
                    && literals_equal(&left, &right) == Some(true)
            });
        equal
            && self.others.iter().all(|link| {
                value(&link.left)
                    .zip(value(&link.right))
                    .is_some_and(|(left, right)| {
                        compare(&left, link.operator, &right) == Some(true)
                    })
            })
    }
}

/// Whether `line`, wherever `source` holds it, is the whole test of an `if`, a
/// `while` or a returned or assigned `a if test else b`, up to a `not` around it: not one line of a
/// longer condition, not an `elif (` whose keyword is on the line above, and
/// not text in a string.
pub(super) fn holds_a_whole_test(line: &str, source: &str) -> bool {
    let Some((_, read)) = links(&predicate_condition(strip_trailing_comment(line))) else {
        return false;
    };
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return false;
    };
    let mut places: BTreeSet<usize> = BTreeSet::new();
    let mut start = 0_usize;
    for text in source.split_inclusive('\n') {
        if text.trim() == line.trim() {
            places.insert(start);
        }
        start += text.len();
    }
    let found = !places.is_empty();
    let holds = |test: &Expr| {
        links(&text_for_range(source, test.range())).is_some_and(|(_, links)| links == read)
    };
    let mut tests = Vec::new();
    visit_statements(&module.body, &mut |statement| {
        // Code around a smaller ternary may drop the difference (#22189).
        let value = match statement {
            Stmt::Return(node) => node.value.as_deref(),
            Stmt::Assign(node) => Some(node.value.as_ref()),
            Stmt::AnnAssign(node) => node.value.as_deref(),
            _ => None,
        };
        let test = match (statement, value) {
            (Stmt::If(node), _) => &node.test,
            (Stmt::While(node), _) => &node.test,
            (_, Some(Expr::IfExp(node))) => &node.test,
            _ => return,
        };
        if holds(test) && !text_for_range(source, statement.range()).starts_with("elif") {
            tests.push(test.range());
        }
    });
    for test in tests {
        let (from, to) = (usize::from(test.start()), usize::from(test.end()));
        places.retain(|start| {
            let end = start + source[*start..].find('\n').unwrap_or(source.len() - start);
            end < from || *start >= to
        });
    }
    found && places.is_empty()
}

/// Whether ordering operators are defined for this scalar literal spelling.
/// Both versions of `None < None` raise `TypeError`.
pub(super) fn has_an_order(literal: &str) -> bool {
    canonical_decimal(literal).is_some()
        || bool_as_decimal(literal).is_some()
        || python_string_literal_value(literal).is_some()
}

/// Whether the condition is negated, and its links in the order they are read.
fn links(condition: &str) -> Option<(bool, Vec<Link>)> {
    let mut expression = parse_expression(condition)?;
    let mut negated = false;
    while let Expr::UnaryOp(operation) = &expression {
        if !matches!(operation.op, UnaryOp::Not) {
            return None;
        }
        negated = !negated;
        expression = operation.operand.as_ref().clone();
    }
    let mut out = Vec::new();
    match &expression {
        Expr::BoolOp(operation) if matches!(operation.op, BoolOp::And) => {
            for value in &operation.values {
                push_links(value, &mut out)?;
            }
        }
        _ => push_links(&expression, &mut out)?,
    }
    Some((negated, out))
}

fn push_links(expression: &Expr, out: &mut Vec<Link>) -> Option<()> {
    let Expr::Compare(comparison) = expression else {
        return None;
    };
    let mut left = operand(&comparison.left)?;
    for (operator, right) in comparison.ops.iter().zip(&comparison.comparators) {
        let right = operand(right)?;
        let operator = match operator {
            CmpOp::Lt => "<",
            CmpOp::LtE => "<=",
            CmpOp::Gt => ">",
            CmpOp::GtE => ">=",
            CmpOp::Eq => "==",
            CmpOp::NotEq => "!=",
            _ => return None,
        };
        out.push(Link {
            left,
            operator,
            right: right.clone(),
        });
        left = right;
    }
    Some(())
}

/// A bare name or a number: an operand whose value a call row can hold.
fn operand(expression: &Expr) -> Option<String> {
    let text = match expression {
        Expr::Name(name) => name.id.to_string(),
        Expr::Constant(constant) => number(&constant.value)?,
        Expr::UnaryOp(operation) if matches!(operation.op, UnaryOp::USub) => {
            let Expr::Constant(constant) = operation.operand.as_ref() else {
                return None;
            };
            format!("-{}", number(&constant.value)?)
        }
        _ => return None,
    };
    is_simple_operand(&text).then_some(text)
}

fn number(value: &Constant) -> Option<String> {
    match value {
        Constant::Int(number) => Some(number.to_string()),
        // A larger float prints as an integer it may not equal: `1e23`.
        Constant::Float(number) if number.abs() < EXACT_FLOAT as f64 => Some(number.to_string()),
        _ => None,
    }
}

/// Whether every rebinding of the parameter `name` in `owner` is
/// `name = int(name)` or `name = float(name)`. An integer argument then
/// compares the same whether or not the conversion ran.
pub(super) fn integer_kept_by_rebinding(source: &str, owner: &PythonOwner, name: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return false;
    };
    let Some(function) = owner_function(&module.body, source, owner) else {
        return false;
    };
    let Some(bound) = body_bound_names(&function.body) else {
        return false;
    };
    let mut kept = 0_usize;
    let mut conversions = BTreeSet::new();
    visit_statements(&function.body, &mut |statement| {
        if let Some(conversion) = converts_in_place(statement, name) {
            kept += 1;
            conversions.insert(conversion);
        }
    });
    kept > 0
        && bound.iter().filter(|other| *other == name).count() == kept
        && !conversions.into_iter().any(|conversion| {
            text_binds_name(source, conversion)
                || binds_in_syntax(&module.body, conversion)
                || owner
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == conversion)
        })
}

/// The bindings a line read misses: `int: object = bool`, `int, x = bool, 1`
/// and a star import. No standard library module, known by its name (#9226),
/// exports another `int` or `float`.
fn binds_in_syntax(body: &[Stmt], name: &str) -> bool {
    let mut binds = false;
    visit_exprs_in_statements(body, &mut |expr| {
        binds |= matches!(expr, Expr::Name(node)
            if node.id.as_str() == name && node.ctx != ExprContext::Load);
    });
    visit_statements(body, &mut |statement| {
        binds |= matches!(statement, Stmt::ImportFrom(import)
        if import.names.iter().any(|alias| alias.name.as_str() == "*")
            && !import.module.as_ref().is_some_and(|module| {
                import.level.is_none_or(|level| level.to_u32() == 0)
                    && names_stdlib_module(module.as_str())
            }));
    });
    binds
}

/// The conversion that `statement` applies to `name` in place.
fn converts_in_place(statement: &Stmt, name: &str) -> Option<&'static str> {
    let is_name =
        |expression: &Expr| matches!(expression, Expr::Name(found) if found.id.as_str() == name);
    let Stmt::Assign(assign) = statement else {
        return None;
    };
    let (Expr::Call(call), [target]) = (assign.value.as_ref(), assign.targets.as_slice()) else {
        return None;
    };
    let Expr::Name(callee) = call.func.as_ref() else {
        return None;
    };
    let [argument] = call.args.as_slice() else {
        return None;
    };
    (is_name(target) && is_name(argument) && call.keywords.is_empty())
        .then(|| {
            ["int", "float"]
                .into_iter()
                .find(|name| callee.id.as_str() == *name)
        })
        .flatten()
}

#[cfg(test)]
mod tests;
