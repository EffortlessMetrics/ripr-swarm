//! Which test calls get to a changed condition that follows earlier guards
//! (#20517).
//!
//! `if value is None: return None` above `if value <= floor: value = floor`
//! leaves the compared parameter as the call passed it, so the boundary can be
//! placed for every call the guard lets through. A call the guard sends away,
//! or one an earlier arm of the same `if` / `elif` chain takes, never reads
//! the changed condition and says nothing about it.
//!
//! The reading is syntax-backed and closed. The changed line must be the whole
//! one-line header of a top-level `if` of the owner or of an `elif` in its
//! chain. Before it the owner may only hold a docstring, plain imports and
//! `if` statements without `else`. A call gets to the edited comparison when
//! every condition above it, and every other operand of its own `and`, has a
//! known result that lets the call through; a call for which an earlier `if`
//! holds must leave there. Without one such call the "rebound" answer stays.

use super::guarded_rebinding::owner_function;
use super::{Binding, CallRow, canonical_decimal, resolve_gate_operand};
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::approx_band::parse_expression;
use crate::analysis::language::python::guard_activation::compare_literal_values;
use crate::analysis::language::python::math_infinity::every_import_is_stdlib_math;
use crate::analysis::language::python::module_constants::PythonModuleConstant;
use crate::analysis::language::python::related_tests::PythonRelatedCandidate;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::SourceText;
use crate::analysis::language::python::truthiness_swap::strip_trailing_comment;
use rustpython_parser::ast::{self, BoolOp, CmpOp, Constant, Expr, Mod, Ranged, Stmt, UnaryOp};
use std::path::Path;

/// The number-shape functions of `math` a guard may call.
const MATH_CHECKS: [&str; 3] = ["isfinite", "isnan", "isinf"];

/// The calls split by whether they evaluate the edited comparison with nothing
/// else deciding the condition.
pub(super) struct Reach {
    pub(super) reaching: Vec<CallRow>,
    pub(super) unreached: Vec<CallRow>,
    /// Calls whose way to the changed condition is not known. They are no
    /// witnesses, and one of them may already sit on the boundary.
    pub(super) unknown: Vec<CallRow>,
    /// The reaching calls that give the old and the new comparison different
    /// results with unequal sides (`n < 5` -> `n >= 5`). Each one is a witness
    /// of the edit away from the boundary, for its own assertion only.
    pub(super) off_boundary: Vec<CallRow>,
    /// One of the calls would get to the comparison with its sides equal, so
    /// that input can be named as the missing one. A guard may send exactly
    /// that input away.
    pub(super) boundary_is_reachable: bool,
}

/// Splits `rows`, or None when the shape is not read or no call is known to
/// get to the changed condition while some call may. `operand` is the rebound
/// parameter and `other` the side it is compared with.
pub(super) fn split(
    (line_text, old_line_text): (&str, Option<&str>),
    (operand, other): (&str, &str),
    owner: &PythonOwner,
    owner_source: &str,
    rows: &[CallRow],
    constants: &[PythonModuleConstant],
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<Reach> {
    let old = conjuncts(old_line_text?)?;
    let new = conjuncts(line_text)?;
    let (edited, old_op) = edited_comparison(&old, &new)?;
    let same_sides = old_op.is_some();
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), owner_source) else {
        return None;
    };
    let function = owner_function(&module.body, owner_source, owner)?;
    let place = Place::find(function, owner, owner_source, line_text)?;
    let reads = Reads {
        source: owner_source,
        owner,
        constants,
        math: place.math_is_imported(&module.body)
            && every_import_is_stdlib_math(owner_source)
            && !related_candidates.iter().any(|candidate| {
                MATH_CHECKS
                    .iter()
                    .any(|name| candidate.test.body_text.contains(name))
            }),
    };
    let mut reach = Reach {
        reaching: Vec::new(),
        unreached: Vec::new(),
        unknown: Vec::new(),
        off_boundary: Vec::new(),
        boundary_is_reachable: false,
    };
    for row in rows {
        let reaches = reads.gets_to(&place, edited, row);
        if reaches == Some(true)
            && old_op.is_some_and(|old_op| reads.differs_off_equality(&place, edited, old_op, row))
        {
            reach.off_boundary.push(row.clone());
        }
        let calls = match reaches {
            Some(true) => &mut reach.reaching,
            Some(false) => &mut reach.unreached,
            None => &mut reach.unknown,
        };
        calls.push(row.clone());
        reach.boundary_is_reachable |= same_sides
            && resolve_gate_operand(other, row, constants).is_some_and(|value| {
                let mut placed = row.clone();
                placed.bindings.insert(
                    operand.to_string(),
                    Binding {
                        value,
                        from_default: false,
                    },
                );
                reads.gets_to(&place, edited, &placed) == Some(true)
            });
    }
    let decided = !reach.unreached.is_empty() && reach.unknown.is_empty();
    (!reach.reaching.is_empty() || decided).then_some(reach)
}

/// One part of a header as written, and for a single comparison its two sides
/// and its operator.
struct Conjunct {
    text: String,
    comparison: Option<([String; 2], &'static str)>,
}

/// The equality and order operators this reading follows.
fn operator(op: &CmpOp) -> Option<&'static str> {
    match op {
        CmpOp::Eq => Some("=="),
        CmpOp::NotEq => Some("!="),
        CmpOp::Lt => Some("<"),
        CmpOp::LtE => Some("<="),
        CmpOp::Gt => Some(">"),
        CmpOp::GtE => Some(">="),
        _ => None,
    }
}

/// The operands of the `and` a one-line `if` / `elif` header tests (or its one
/// condition), with the header's keyword first.
fn conjuncts(line: &str) -> Option<Vec<Conjunct>> {
    let line = strip_trailing_comment(line).trim();
    let (keyword, condition) = line.split_once(' ')?;
    if !matches!(keyword, "if" | "elif") {
        return None;
    }
    let condition = condition.trim_end().strip_suffix(':')?;
    let parsed = parse_expression(condition)?;
    // `parse_expression` puts the text on a line of its own after this prefix.
    let shift = "_ = (\n".len();
    let written = |expr: &Expr| {
        let range = expr.range();
        condition
            .get(
                usize::from(range.start()).checked_sub(shift)?
                    ..usize::from(range.end()).checked_sub(shift)?,
            )
            .map(str::to_string)
    };
    let mut parts = vec![Conjunct {
        text: keyword.to_string(),
        comparison: None,
    }];
    for operand in and_operands(&parsed) {
        let comparison = match operand {
            Expr::Compare(compare) => match (compare.ops.as_slice(), &compare.comparators[..]) {
                ([op], [right]) => {
                    let sides = [written(&compare.left)?, written(right)?];
                    operator(op).map(|op| (sides, op))
                }
                _ => None,
            },
            _ => None,
        };
        parts.push(Conjunct {
            text: written(operand)?,
            comparison,
        });
    }
    Some(parts)
}

fn and_operands(condition: &Expr) -> Vec<&Expr> {
    match condition {
        Expr::BoolOp(both) if both.op == BoolOp::And => both.values.iter().collect(),
        _ => vec![condition],
    }
}

/// The place, among the operands, of the one comparison the edit changed. An
/// edit that keeps the operands has to change the result where they are equal:
/// `n == 5` -> `n >= 5` does not, so an input there says nothing about it.
/// Also the old operator when the edit keeps the operands.
fn edited_comparison(old: &[Conjunct], new: &[Conjunct]) -> Option<(usize, Option<&'static str>)> {
    if old.len() != new.len() {
        return None;
    }
    let mut changed = old
        .iter()
        .zip(new)
        .enumerate()
        .filter(|(_, (old, new))| old.text != new.text);
    let (index, (old, new)) = changed.next()?;
    let ((old_sides, old_op), (new_sides, new_op)) =
        (old.comparison.as_ref()?, new.comparison.as_ref()?);
    let holds_at_equality = |op: &str| matches!(op, "==" | "<=" | ">=");
    let same_sides = old_sides == new_sides;
    if changed.next().is_some()
        || (same_sides && holds_at_equality(old_op) == holds_at_equality(new_op))
    {
        return None;
    }
    Some((index.checked_sub(1)?, same_sides.then_some(*old_op)))
}

/// The changed condition in the parsed owner.
struct Place<'a> {
    condition: &'a Expr,
    /// The conditions evaluated before it, in order, and whether a call for
    /// which one holds is known never to get to the changed condition.
    earlier: Vec<(&'a Expr, bool)>,
    imports: Vec<&'a Stmt>,
}

impl<'a> Place<'a> {
    fn find(
        function: &'a ast::StmtFunctionDef,
        owner: &PythonOwner,
        source: &str,
        changed_line_text: &str,
    ) -> Option<Self> {
        let changed = changed_line_text.trim();
        // The same text elsewhere in the owner leaves the changed line's place
        // unknown.
        let mut lines = source
            .lines()
            .enumerate()
            .skip(owner.start_line.saturating_sub(1))
            .take(owner.end_line + 1 - owner.start_line)
            .filter(|(_, line)| line.trim() == changed);
        let changed_line = lines.next()?.0 + 1;
        if lines.next().is_some() {
            return None;
        }
        let text = SourceText::new(source);
        let line_of = |expr: &Expr| text.line_for_offset(usize::from(expr.range().start()));
        let mut earlier = Vec::new();
        let mut imports = Vec::new();
        for stmt in &function.body {
            match stmt {
                Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_)) => {}
                Stmt::Import(import)
                    if import.names.iter().all(|alias| {
                        let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                        owner
                            .parameters
                            .iter()
                            .all(|parameter| parameter.name != bound.as_str())
                    }) =>
                {
                    imports.push(stmt);
                }
                Stmt::If(first) => {
                    let mut arm = first;
                    let guards = earlier.len();
                    loop {
                        if line_of(&arm.test) == changed_line {
                            return Some(Self {
                                condition: &arm.test,
                                earlier,
                                imports,
                            });
                        }
                        earlier.push((arm.test.as_ref(), true));
                        match arm.orelse.as_slice() {
                            [Stmt::If(next)] => arm = next,
                            _ => break,
                        }
                    }
                    // The changed line is not in this chain, so the chain has
                    // to be one guard whose arm leaves the owner.
                    if !first.orelse.is_empty() {
                        return None;
                    }
                    let leaves =
                        matches!(first.body.last(), Some(Stmt::Return(_) | Stmt::Raise(_)));
                    earlier.truncate(guards);
                    earlier.push((first.test.as_ref(), leaves));
                }
                _ => return None,
            }
        }
        None
    }

    /// Whether `import math` ran before the conditions: at module scope or
    /// above them in the owner.
    fn math_is_imported(&self, module: &[Stmt]) -> bool {
        module
            .iter()
            .chain(self.imports.iter().copied())
            .any(|stmt| {
                matches!(stmt, Stmt::Import(import)
                    if import.names.iter().any(|alias| alias.name.as_str() == "math"))
            })
    }
}

/// Reads a condition for one call. Every answer is one Python reaches without
/// raising.
struct Reads<'a> {
    source: &'a str,
    owner: &'a PythonOwner,
    constants: &'a [PythonModuleConstant],
    /// `math` names the standard library's module here.
    math: bool,
}

impl Reads<'_> {
    /// Whether the call evaluates the edited comparison (the operand at
    /// `edited`) with every other operand true.
    fn gets_to(&self, place: &Place<'_>, edited: usize, row: &CallRow) -> Option<bool> {
        for (condition, leaves) in &place.earlier {
            if self.holds(condition, row)? {
                return leaves.then_some(false);
            }
        }
        for (index, operand) in and_operands(place.condition).into_iter().enumerate() {
            if index != edited && !self.holds(operand, row)? {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Whether the call gives the old and the new edited comparison different
    /// results with unequal sides.
    fn differs_off_equality(
        &self,
        place: &Place<'_>,
        edited: usize,
        old_op: &str,
        row: &CallRow,
    ) -> bool {
        let Some(Expr::Compare(new)) = and_operands(place.condition).get(edited).copied() else {
            return false;
        };
        let ([op], [right]) = (new.ops.as_slice(), new.comparators.as_slice()) else {
            return false;
        };
        let (Some(new_op), Some(left), Some(right)) = (
            operator(op),
            self.value(&new.left, row),
            self.value(right, row),
        ) else {
            return false;
        };
        let result = |op: &str| compare_literal_values(&left, op, &right);
        result("==") == Some(false)
            && matches!((result(old_op), result(new_op)), (Some(old), Some(new)) if old != new)
    }

    fn holds(&self, condition: &Expr, row: &CallRow) -> Option<bool> {
        match condition {
            Expr::BoolOp(found) => {
                let decides = found.op == BoolOp::Or;
                for value in &found.values {
                    if self.holds(value, row)? == decides {
                        return Some(decides);
                    }
                }
                Some(!decides)
            }
            Expr::UnaryOp(found) if found.op == UnaryOp::Not => {
                self.holds(&found.operand, row).map(|holds| !holds)
            }
            Expr::Compare(found) => {
                let ([op], [right]) = (found.ops.as_slice(), found.comparators.as_slice()) else {
                    return None;
                };
                let (left, right) = (self.value(&found.left, row)?, self.value(right, row)?);
                let op = match op {
                    CmpOp::Is if right == "None" => return Some(left == "None"),
                    CmpOp::IsNot if right == "None" => return Some(left != "None"),
                    _ => operator(op)?,
                };
                compare_literal_values(&left, op, &right)
            }
            Expr::Name(_) => match self.value(condition, row)?.as_str() {
                "None" | "False" => Some(false),
                "True" => Some(true),
                number => canonical_decimal(number).map(|number| number != "0"),
            },
            Expr::Call(call) => self.math_check(call, row),
            _ => None,
        }
    }

    /// `math.isfinite(x)` and its siblings for a plain decimal number,
    /// which is always finite here: an exponent (`1e999`) or a number of 16 or
    /// more characters is not read.
    fn math_check(&self, call: &ast::ExprCall, row: &CallRow) -> Option<bool> {
        let (Expr::Attribute(function), [argument]) = (call.func.as_ref(), call.args.as_slice())
        else {
            return None;
        };
        let known = self.math
            && call.keywords.is_empty()
            && matches!(function.value.as_ref(), Expr::Name(name) if name.id.as_str() == "math")
            && MATH_CHECKS.contains(&function.attr.as_str());
        let number = canonical_decimal(&self.value(argument, row)?)?;
        (known && number.len() < 16).then(|| function.attr.as_str() == "isfinite")
    }

    /// The literal a name or a written literal stands for in this call.
    fn value(&self, operand: &Expr, row: &CallRow) -> Option<String> {
        let literal = match operand {
            Expr::Name(name) => match row.bindings.get(name.id.as_str()) {
                Some(binding) => binding.value.clone(),
                // A parameter this call gives no literal hides a constant of
                // the same name.
                None if self
                    .owner
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == name.id.as_str()) =>
                {
                    return None;
                }
                None => self
                    .constants
                    .iter()
                    .find(|constant| constant.name == name.id.as_str())?
                    .value
                    .clone(),
            },
            Expr::Constant(found) => {
                if matches!(found.value, Constant::Ellipsis) {
                    return None;
                }
                self.written(operand)?
            }
            Expr::UnaryOp(found)
                if found.op == UnaryOp::USub
                    && matches!(found.operand.as_ref(), Expr::Constant(_)) =>
            {
                self.written(operand)?
            }
            _ => return None,
        };
        let readable = matches!(literal.as_str(), "None" | "True" | "False")
            || canonical_decimal(&literal).is_some()
            || literal.starts_with(['"', '\'']);
        readable.then_some(literal)
    }

    fn written(&self, expr: &Expr) -> Option<String> {
        let range = expr.range();
        self.source
            .get(usize::from(range.start())..usize::from(range.end()))
            .map(str::to_string)
    }
}
