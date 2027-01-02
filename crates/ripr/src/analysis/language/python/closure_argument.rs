//! A changed literal argument of a call to a short-circuiting local closure
//! (#18096).
//!
//! `permitted("medication")` to `permitted("note")` where the owner defines
//! `def permitted(name): return user is None or user.has_perm(name)` changes
//! the result only for a call whose `user` lets the argument be read. A strong
//! exact-value assertion whose every call leaves `user` at `None` passes
//! before and after the edit, so reach plus a strong oracle does not
//! discriminate it.
//!
//! The rule reads one shape: the edit changes one scalar literal that is the
//! sole argument of `name(<literal>)`; `name` is the owner's one nested
//! `def name(p): return <guard> or|and ...`; `<guard>` is `Z`, `not Z`,
//! `Z is None` or `Z is not None` over an owner parameter `Z` that the owner
//! never rebinds and `p` never appears in; and every strong related call
//! binds `Z` to a literal that settles the connective (`or` on a true guard,
//! `and` on a false one), so the argument is never read. Any other callee
//! shape, a guard the calls leave open, an unreadable binding, or no call at
//! all, leaves the verdict to the other rules.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{literal_value, strong_owner_call_values};
use super::discriminators::python_string_literal_value;
use super::module_constants::{
    closure_owner_scope_names, visit_exprs_in_statements, walk_arguments,
};
use super::related_tests::PythonRelatedCandidate;
use super::sink_alignment::target_binds_name;
use super::term_activation::{PythonTermEvidence, offset_of_line_code};
use super::test_local_literal::arguments_name;
use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
use crate::domain::{OwnerKind, ValueContext};
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextSize;

type Token = (Tok, String, usize);

/// The closure called by the changed line, and the argument edit.
struct ChangedClosureCall {
    callee: String,
    old_column: usize,
    new_column: usize,
    old: String,
    new: String,
}

/// How the closure's first operand reads the free variable.
enum GuardShape {
    Truthy,
    Falsy,
    IsNone,
    IsNotNone,
}

/// The settled connective of a closure body.
struct ClosureGuard {
    free: String,
    shape: GuardShape,
    /// `or` returns at a true guard; `and` at a false one.
    settles_when: bool,
    operand: String,
}

/// Inactive-argument evidence for a changed line, or None when the change is
/// not the supported shape or any strong related call leaves the guard open.
pub(super) fn python_inactive_closure_argument_evidence(
    line: usize,
    old_line: &str,
    new_line: &str,
    owner: &PythonOwner,
    owner_source: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonTermEvidence> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return None;
    }
    let call = changed_closure_call(old_line, new_line)?;
    let guard = closure_guard(owner, owner_source, line, &call)?;
    let rows = strong_owner_call_values(owner, related_candidates, focus)?;
    if rows.is_empty() {
        return None;
    }
    let mut observed_values = Vec::new();
    for row in &rows {
        let value = row.values.get(&guard.free)?;
        if guard_value(&guard.shape, value)? != guard.settles_when {
            return None;
        }
        observed_values.push(ValueFact {
            file: Some(row.file.clone()),
            line: row.line,
            text: row.text.clone(),
            value: format!("{} = {value}", guard.free),
            context: ValueContext::FunctionArgument,
        });
    }
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    let discriminator = if guard.settles_when {
        format!("not ({})", guard.operand)
    } else {
        guard.operand.clone()
    };
    Some(PythonTermEvidence {
        reason: format!(
            "static evidence settles `{callee}` on `{operand}` in every strong related test call ({free} is bound to a value that returns before the argument is read), so `{callee}({old})` and `{callee}({new})` give those calls the same result",
            callee = call.callee,
            operand = guard.operand,
            free = guard.free,
            old = call.old,
            new = call.new,
        ),
        infection: format!(
            "Related tests reach the changed call, but every strong related test call settles `{}` before it reads its argument.",
            call.callee
        ),
        discriminator: Some(discriminator),
        observed_values,
    })
}

/// A sole literal argument edit in a comprehension element skipped on
/// both sides has no runtime effect (#19111). The iterable and filters
/// themselves still run, as do sibling expressions on the same line.
pub(super) fn skipped_comprehension_argument(old: &str, new: &str) -> bool {
    if !new.trim_start().starts_with("return ") || !new.contains("for") {
        return false;
    }
    let Some(call) = changed_closure_call(old, new) else {
        return false;
    };
    [(old, call.old_column), (new, call.new_column)]
        .into_iter()
        .all(|(line, column)| {
            let Ok(offset) = TextSize::try_from(column) else {
                return false;
            };
            let Ok(Mod::Module(module)) = super::source_facts::parse_module_result(
                std::path::Path::new("<return>"),
                line.trim(),
            ) else {
                return false;
            };
            let [Stmt::Return(_)] = module.body.as_slice() else {
                return false;
            };
            let element = |expr: &Expr| {
                matches!(expr, Expr::Call(inner)
                if matches!(inner.func.as_ref(), Expr::Name(name)
                    if name.range().start() == offset && name.id.as_str() == call.callee))
            };
            let mut skipped = false;
            visit_exprs_in_statements(&module.body, &mut |expr| {
                let generators = match expr {
                    Expr::ListComp(comp) if element(&comp.elt) => &comp.generators,
                    Expr::SetComp(comp) if element(&comp.elt) => &comp.generators,
                    Expr::DictComp(comp) if element(&comp.key) || element(&comp.value) => {
                        &comp.generators
                    }
                    _ => return,
                };
                skipped |= generators.iter().any(|generator| {
                !generator.is_async
                    && (matches!(&generator.iter, Expr::List(items) if items.elts.is_empty())
                        || matches!(&generator.iter, Expr::Tuple(items) if items.elts.is_empty())
                        || generator.ifs.iter().any(|filter| {
                            matches!(filter, Expr::Constant(literal)
                            if matches!(literal.value, ast::Constant::Bool(false)))
                        }))
            });
            });
            skipped
        })
}

/// The one literal argument both lines pass to a `name(...)` call, as spelled.
fn changed_closure_call(old_line: &str, new_line: &str) -> Option<ChangedClosureCall> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old_line.get(..indent(old_line)) != new_line.get(..indent(new_line)) {
        return None;
    }
    let old = spellings(old_line)?;
    let new = spellings(new_line)?;
    if old.len() != new.len() {
        return None;
    }
    let differing: Vec<usize> = (0..new.len())
        .filter(|&i| old[i].0 != new[i].0 || old[i].1 != new[i].1)
        .collect();
    let [i] = differing.as_slice() else {
        return None;
    };
    let i = *i;
    let scalar = |tok: &Tok| {
        matches!(
            tok,
            Tok::Int { .. } | Tok::Float { .. } | Tok::None | Tok::True | Tok::False
        ) || matches!(tok, Tok::String { kind, .. } if !kind.is_any_fstring())
    };
    let at = |offset: isize| new.get(i.checked_add_signed(offset)?);
    let attribute = matches!(at(-3), Some((Tok::Dot, ..)));
    let (callee, column) = match (at(-2), at(-1), at(1)) {
        (Some((Tok::Name { .. }, name, column)), Some((Tok::Lpar, ..)), Some((Tok::Rpar, ..)))
            if !attribute && scalar(&old[i].0) && scalar(&new[i].0) =>
        {
            (name.clone(), *column)
        }
        _ => return None,
    };
    // Two spellings of one value (`1000`, `1_000`) are no change.
    let unseparated = |text: &str| literal_value(text).unwrap_or_else(|| text.to_string());
    if unseparated(&old[i].1) == unseparated(&new[i].1) {
        return None;
    }
    Some(ChangedClosureCall {
        callee,
        old_column: old.get(i.checked_sub(2)?)?.2,
        new_column: column,
        old: old[i].1.clone(),
        new: new[i].1.clone(),
    })
}

fn spellings(line: &str) -> Option<Vec<Token>> {
    let text = line.trim();
    let mut tokens = Vec::new();
    let mut code_end = 0usize;
    for result in lex(text, Mode::Module) {
        let (tok, range) = result.ok()?;
        if tok == Tok::Newline {
            continue;
        }
        let (start, end) = (usize::from(range.start()), usize::from(range.end()));
        code_end = code_end.max(end);
        tokens.push((tok, text.get(start..end)?.to_string(), start));
    }
    text.get(code_end..)
        .is_some_and(|rest| rest.trim().is_empty())
        .then_some(tokens)
}

/// The closure `callee` as the owner's one top-level `def` of that name, when
/// its body is one `return <guard> or|and ...` over an owner parameter.
fn closure_guard(
    owner: &PythonOwner,
    owner_source: &str,
    line: usize,
    call: &ChangedClosureCall,
) -> Option<ClosureGuard> {
    let callee = call.callee.as_str();
    let lines: Vec<&str> = owner_source
        .lines()
        .skip(owner.start_line.checked_sub(1)?)
        .take(owner.end_line.checked_sub(owner.start_line)? + 1)
        .collect();
    let indent = lines
        .first()
        .map(|line| line.len() - line.trim_start().len())?;
    let text: String = lines
        .iter()
        .map(|line| line.get(indent..).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    let Ok(Mod::Module(module)) =
        super::source_facts::parse_module_result(std::path::Path::new("<owner>"), &text)
    else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    // The callee name and the guarded variable are each bound once in the
    // owner's scope: the nested `def` and the owner's parameter.
    let names = closure_owner_scope_names(&function.args, &function.body, &text)?;
    if names.iter().filter(|name| name.as_str() == callee).count() != 1
        || owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == callee)
    {
        return None;
    }
    let closure = function.body.iter().find_map(|statement| match statement {
        Stmt::FunctionDef(inner) if inner.name.as_str() == callee => Some(inner),
        _ => None,
    })?;
    let args = closure.args.as_ref();
    let [argument] = args.args.as_slice() else {
        return None;
    };
    if !args.posonlyargs.is_empty()
        || !args.kwonlyargs.is_empty()
        || args.vararg.is_some()
        || args.kwarg.is_some()
        || !closure.decorator_list.is_empty()
    {
        return None;
    }
    let [Stmt::Return(returned)] = closure.body.as_slice() else {
        return None;
    };
    let Some(Expr::BoolOp(operation)) = returned.value.as_deref() else {
        return None;
    };
    let settles_when = match operation.op {
        ast::BoolOp::Or => true,
        ast::BoolOp::And => false,
    };
    let (free, shape, operand) = guard_operand(operation.values.first()?)?;
    let parameter = argument.def.arg.as_str();
    if free == parameter
        || !owner
            .parameters
            .iter()
            .any(|candidate| candidate.name == free)
        || names.iter().filter(|name| name.as_str() == free).count() != 1
    {
        return None;
    }
    // The owner may bind the closure exactly once yet a nearer expression
    // scope may supply this particular call's callee (#19111).
    let start = offset_of_line_code(&text, line.checked_sub(owner.start_line)? + 1)?;
    let offset = start.checked_add(TextSize::try_from(call.new_column).ok()?)?;
    let mut shadowed = false;
    visit_exprs_in_statements(&function.body, &mut |expr| {
        shadowed |= shadows_callee(expr, callee, offset);
    });
    if shadowed {
        return None;
    }
    Some(ClosureGuard {
        free,
        shape,
        settles_when,
        operand,
    })
}

/// Only enclosing scopes count. Lambda defaults and the first iterable of a
/// comprehension run in the surrounding scope, before its names are bound.
fn shadows_callee(expr: &Expr, name: &str, offset: TextSize) -> bool {
    if !expr.range().contains(offset) {
        return false;
    }
    let generators = match expr {
        Expr::ListComp(comp) => &comp.generators,
        Expr::SetComp(comp) => &comp.generators,
        Expr::DictComp(comp) => &comp.generators,
        Expr::GeneratorExp(comp) => &comp.generators,
        Expr::Lambda(lambda) => {
            if lambda.body.range().contains(offset) {
                return arguments_name(&lambda.args, name);
            }
            // The shared expression walk visits only a lambda's body. A
            // default may itself contain a comprehension or another lambda.
            let mut shadowed = false;
            walk_arguments(&lambda.args, &mut |arg| {
                shadowed |= shadows_callee(arg, name, offset);
            });
            return shadowed;
        }
        _ => return false,
    };
    !generators
        .first()
        .is_some_and(|first| first.iter.range().contains(offset))
        && generators
            .iter()
            .any(|generator| target_binds_name(&generator.target, name))
}

fn guard_operand(expression: &Expr) -> Option<(String, GuardShape, String)> {
    match expression {
        Expr::Name(name) => {
            let id = name.id.to_string();
            Some((id.clone(), GuardShape::Truthy, id))
        }
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => {
            let Expr::Name(name) = unary.operand.as_ref() else {
                return None;
            };
            let id = name.id.to_string();
            Some((id.clone(), GuardShape::Falsy, format!("not {id}")))
        }
        Expr::Compare(compare) => {
            let Expr::Name(name) = compare.left.as_ref() else {
                return None;
            };
            let ([op], [Expr::Constant(constant)]) =
                (compare.ops.as_slice(), compare.comparators.as_slice())
            else {
                return None;
            };
            if !matches!(constant.value, ast::Constant::None) {
                return None;
            }
            let id = name.id.to_string();
            match op {
                ast::CmpOp::Is => Some((id.clone(), GuardShape::IsNone, format!("{id} is None"))),
                ast::CmpOp::IsNot => Some((
                    id.clone(),
                    GuardShape::IsNotNone,
                    format!("{id} is not None"),
                )),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The guard's truth value for a bound literal; None when the value is not a
/// literal this reader can judge.
fn guard_value(shape: &GuardShape, value: &str) -> Option<bool> {
    let is_none = match value.trim() {
        "None" => Some(true),
        text if text == "True"
            || text == "False"
            || python_string_literal_value(text).is_some()
            || literal_value(text).is_some() =>
        {
            Some(false)
        }
        _ => None,
    }?;
    let truthy = match value.trim() {
        "None" | "False" => false,
        "True" => true,
        text => match python_string_literal_value(text) {
            Some(string) => !string.is_empty(),
            None => text
                .replace('_', "")
                .parse::<f64>()
                .map(|number| number != 0.0)
                .ok()?,
        },
    };
    Some(match shape {
        GuardShape::Truthy => truthy,
        GuardShape::Falsy => !truthy,
        GuardShape::IsNone => is_none,
        GuardShape::IsNotNone => !is_none,
    })
}
