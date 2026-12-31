//! A whole result pinned with `is None` is a singleton oracle. Credit that
//! exact oracle only for a concrete call that completes with None on one side
//! and raises or returns a different literal on the other (#18100 J2).

use super::PythonOwner;
use super::boundary::{Binding, CallRow, literal_value};
use super::fixtures::is_literal_argument;
use super::guard_atoms::guard_condition_holds;
use super::module_constants::ModuleBindingFacts;
use super::module_value::{assertion_text_expression, keep_unshadowed, with_line_replaced};
use super::oracles::direct_none_call;
use super::related_tests::{PythonRelatedCandidate, owner_module_callees};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, test_body};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub(super) struct Witnesses {
    observed: BTreeSet<(PathBuf, usize, String)>,
    pub(super) unresolved: bool,
    /// A direct pin with bound inputs reaches a validator's first guard.
    /// It can establish a missing input independently of the return value.
    pub(super) validator_guard: bool,
    pub(super) same_result: Option<String>,
}

impl Witnesses {
    pub(super) fn credits(
        &self,
        assertion: &super::sink_alignment::CreditedAssertion,
        candidates: &[PythonRelatedCandidate<'_>],
    ) -> bool {
        candidates.iter().any(|candidate| {
            let test = candidate.test;
            test.file == assertion.test_file
                && test.name == assertion.test_name
                && test.assertions.iter().any(|pin| {
                    pin.text == assertion.text
                        && self.observed.contains(&(
                            test.file.clone(),
                            pin.line,
                            pin.gate_text.clone(),
                        ))
                })
        })
    }
}

fn pin(text: &str) -> Option<Expr> {
    if !text.contains("None") || !text.contains("is") {
        return None;
    }
    // Extracted gate text omits the outer parentheses of a multiline assert.
    let expression = assertion_text_expression(text).or_else(|| {
        assertion_text_expression(&format!("assert ({})", text.strip_prefix("assert ")?))
    })?;
    direct_none_call(&expression)?;
    Some(expression)
}

pub(super) fn admits(
    pins: Option<&Witnesses>,
    file: &Path,
    line: Option<usize>,
    text: &str,
) -> bool {
    pin(text).is_none()
        || pins.zip(line).is_some_and(|(pins, line)| {
            pins.observed
                .contains(&(file.to_path_buf(), line, text.to_owned()))
        })
}

// The boundary may supply a test input even when the return is computed.
// Earlier statements could intercept that input. A skip or an unread raise
// is not an ordinary validator failure (#21964).
fn first_guard_raises(
    body: &[Stmt],
    source: &SourceText<'_>,
    line: usize,
    raises: &Raisable,
) -> bool {
    let mut body = body.iter().skip_while(
        |stmt| matches!(stmt, Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_))),
    );
    let Some(Stmt::If(guard)) = body.next() else {
        return false;
    };
    source.line_for_offset(usize::from(guard.start())) == line
        && matches!(guard.body.as_slice(), [Stmt::Raise(raise)] if raises.fails(raise))
        && match guard.orelse.first().or_else(|| body.next()) {
            None => true,
            Some(Stmt::Return(ret)) => ret
                .value
                .as_deref()
                .is_none_or(|value| completes_normally(value, &guard.test)),
            _ => false,
        }
}

// Evaluating a return expression can raise the very same exception as the
// guard. A literal dictionary's get on the compared number always completes,
// even when the result reader cannot tell whether the value will be None.
fn completes_normally(value: &Expr, condition: &Expr) -> bool {
    if is_literal_argument(value) {
        return true;
    }
    let (Expr::Call(call), Expr::Compare(compare)) = (value, condition) else {
        return false;
    };
    let (Expr::Attribute(method), [Expr::Name(key)]) = (&*call.func, call.args.as_slice()) else {
        return false;
    };
    let Expr::Dict(dict) = &*method.value else {
        return false;
    };
    let compared_key = |operand: &Expr| matches!(operand, Expr::Name(name) if name.id == key.id);
    method.attr.as_str() == "get"
        && call.keywords.is_empty()
        && (compared_key(&compare.left) || compare.comparators.iter().any(compared_key))
        && dict
            .keys
            .iter()
            .all(|key| key.as_ref().is_some_and(is_literal_argument))
        && dict.values.iter().all(is_literal_argument)
}

pub(super) fn witnesses(
    owner: &PythonOwner,
    line: usize,
    old_line: &str,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<Witnesses> {
    if owner.owner_kind != Some(crate::domain::OwnerKind::Function)
        || owner.term_facts.may_yield()
        || !owner.decorators.is_empty()
        || !candidates.iter().any(|candidate| {
            candidate.relation.uses_oracle()
                && candidate
                    .test
                    .assertions
                    .iter()
                    .any(|a| pin(&a.gate_text).is_some())
        })
    {
        return None;
    }
    let old = with_line_replaced(source, line, old_line)?;
    let Mod::Module(before) = parse_module_result(&owner.file, &old).ok()? else {
        return None;
    };
    let Mod::Module(after) = parse_module_result(&owner.file, source).ok()? else {
        return None;
    };
    let old_source = SourceText::new(&old);
    let new_source = SourceText::new(source);
    let old_raises = Raisable::of(&old, &before.body);
    let new_raises = Raisable::of(source, &after.body);
    let before = owner_function(owner, &old_source, &before.body);
    let after = owner_function(owner, &new_source, &after.body);
    if line == owner.start_line {
        return None;
    }
    let mut pins = Witnesses::default();
    for candidate in candidates.iter().filter(|c| c.relation.uses_oracle()) {
        let test = candidate.test;
        let callees = keep_unshadowed(test, owner_module_callees(test, owner));
        if callees.is_empty() || test.constant_rebinding.assigns_attribute(&owner.name) {
            continue;
        }
        let test_statements = test_body(test);
        for assertion in &test.assertions {
            let Some(expr) = pin(&assertion.gate_text) else {
                continue;
            };
            let Some((name, call)) = direct_none_call(&expr) else {
                continue;
            };
            if !callees.contains(&name)
                || !call.keywords.is_empty()
                || !call.args.iter().all(|arg| matches!(arg, Expr::Constant(_)))
            {
                continue;
            }
            let Some((before, after)) = before.zip(after) else {
                pins.unresolved = true;
                continue;
            };
            // Use the parsed statement at this assertion's exact byte span.
            // A surrounding handler or context manager can absorb the raise,
            // and a conditional or loop can prevent the assertion from running.
            let direct = test_statements.as_deref().and_then(|body| {
                for stmt in body {
                    if let Stmt::Assert(a) = stmt
                        && Some(a.range) == assertion.source_range
                    {
                        return Some(a);
                    }
                    // An earlier conditional return, skip or failing call can
                    // keep a later top-level assertion from running.
                    match stmt {
                        Stmt::Pass(_) => {}
                        Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_)) => {}
                        Stmt::Assign(assign)
                            if matches!(assign.value.as_ref(), Expr::Constant(_))
                                && assign
                                    .targets
                                    .iter()
                                    .all(|target| matches!(target, Expr::Name(_))) => {}
                        _ => break,
                    }
                }
                None
            });
            let Some((_, call)) = direct.and_then(|a| direct_none_call(&a.test)) else {
                pins.unresolved = true;
                continue;
            };
            // The arguments bind by one parameter list; an edit that renames or
            // reorders it gives the same call a different meaning per version.
            let names = |function: &ast::StmtFunctionDef| {
                function
                    .args
                    .args
                    .iter()
                    .map(|parameter| parameter.def.arg.to_string())
                    .collect::<Vec<_>>()
            };
            if call.args.len() != after.args.args.len() || names(before) != names(after) {
                pins.unresolved = true;
                continue;
            }
            let bindings = after
                .args
                .args
                .iter()
                .zip(&call.args)
                .map(|(parameter, arg)| {
                    let raw = test
                        .body_text
                        .get(std::ops::Range::<usize>::from(arg.range()))?;
                    // The guard reader compares scalar literal spellings. Use
                    // the Python value of a string (including joined/escaped
                    // literals) only if that reader can represent it exactly.
                    let value = if let Expr::Constant(c) = arg
                        && let Constant::Str(decoded) = &c.value
                    {
                        let spelling = serde_json::to_string(decoded).ok()?;
                        (super::discriminators::python_string_literal_value(&spelling).as_ref()
                            == Some(decoded))
                        .then_some(spelling)?
                    } else {
                        literal_value(raw)?
                    };
                    Some((
                        parameter.def.arg.to_string(),
                        Binding {
                            value,
                            from_default: false,
                        },
                    ))
                })
                .collect::<Option<_>>();
            let Some(bindings) = bindings else {
                pins.unresolved = true;
                continue;
            };
            let row = CallRow {
                expansion: None,
                file: test.file.clone(),
                line: assertion.line,
                text: assertion.text.clone(),
                bindings,
                elements: Default::default(),
                dict_keys: Default::default(),
                dict_displays: Default::default(),
                lengths: Default::default(),
                call_start: None,
            };
            pins.validator_guard |= first_guard_raises(&after.body, &new_source, line, &new_raises);
            let old_outcome = outcome(owner, &old_source, &old_raises, &row, &before.body, 0);
            let new_outcome = outcome(owner, &new_source, &new_raises, &row, &after.body, 0);
            let Some((old, new)) = old_outcome.zip(new_outcome) else {
                pins.unresolved = true;
                continue;
            };
            if old.accepted() != new.accepted() {
                pins.observed.insert((
                    test.file.clone(),
                    assertion.line,
                    assertion.gate_text.clone(),
                ));
            } else if pins.same_result.is_none() {
                let mut note = format!(
                    "An existing assertion checks whether `{}` returns None, and its input gives the same assertion result on both versions.",
                    owner.name
                );
                if let Some(example) = alternate_none_check(
                    owner,
                    line,
                    &name,
                    [
                        (before, &old_source, &old_raises),
                        (after, &new_source, &new_raises),
                    ],
                    row,
                ) {
                    note.push(' ');
                    note.push_str(&example);
                }
                pins.same_result = Some(note);
            }
        }
    }
    Some(pins)
}

/// Try the changed guard's own literals, before then after. Only name an input
/// when evaluating the whole function on it flips the exact None check.
fn alternate_none_check(
    owner: &PythonOwner,
    line: usize,
    callee: &str,
    versions: [(&ast::StmtFunctionDef, &SourceText<'_>, &Raisable); 2],
    mut row: CallRow,
) -> Option<String> {
    if row.bindings.len() != 1 {
        return None;
    }
    let [
        (before, old_source, old_raises),
        (after, new_source, new_raises),
    ] = versions;
    for (function, source, _) in versions {
        let literals = function.body.iter().find_map(|stmt| {
            let Stmt::If(guard) = stmt else { return None };
            let Expr::Compare(compare) = guard.test.as_ref() else {
                return None;
            };
            let Expr::Name(arg) = compare.left.as_ref() else {
                return None;
            };
            if source.line_for_offset(usize::from(guard.range.start())) != line
                || !row.bindings.contains_key(arg.id.as_str())
            {
                return None;
            }
            match (compare.ops.as_slice(), compare.comparators.as_slice()) {
                ([ast::CmpOp::Eq | ast::CmpOp::NotEq], [value]) => {
                    Some(std::slice::from_ref(value))
                }
                ([ast::CmpOp::In | ast::CmpOp::NotIn], [Expr::List(list)]) => {
                    Some(list.elts.as_slice())
                }
                ([ast::CmpOp::In | ast::CmpOp::NotIn], [Expr::Tuple(tuple)]) => {
                    Some(tuple.elts.as_slice())
                }
                _ => None,
            }
        });
        // Bound both the model work and the displayed source literal.
        for expr in literals.unwrap_or_default().iter().take(8) {
            let Expr::Constant(value) = expr else {
                continue;
            };
            let Constant::Str(value) = &value.value else {
                continue;
            };
            let raw = source.get(std::ops::Range::<usize>::from(expr.range()))?;
            if raw.len() > 80
                || raw.contains(['\\', '`'])
                || raw.chars().any(char::is_control)
                || super::discriminators::python_string_literal_value(raw).as_ref() != Some(value)
            {
                continue;
            }
            row.bindings.values_mut().next()?.value = raw.to_owned();
            let old = outcome(owner, old_source, old_raises, &row, &before.body, 0);
            let new = outcome(owner, new_source, new_raises, &row, &after.body, 0);
            if let Some((old, new)) = old.zip(new)
                && old.accepted() != new.accepted()
            {
                let (passes, fails) = if old.accepted() {
                    ("before", "after")
                } else {
                    ("after", "before")
                };
                return Some(format!(
                    "The additional check `assert {callee}({raw}) is None` passes {passes} the edit and fails {fails} it."
                ));
            }
        }
    }
    None
}

fn owner_function<'a>(
    owner: &PythonOwner,
    source: &SourceText<'_>,
    statements: &'a [Stmt],
) -> Option<&'a ast::StmtFunctionDef> {
    if !ModuleBindingFacts::of(source, statements).bound_once(&owner.name) {
        return None;
    }
    statements.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(f)
            if f.name.as_str() == owner.name
                && source.line_for_offset(usize::from(f.range.start())) == owner.start_line
                && f.decorator_list.is_empty()
                && f.args.vararg.is_none()
                && f.args.kwarg.is_none()
                && f.args.posonlyargs.is_empty()
                && f.args.kwonlyargs.is_empty()
                && f.args.args.iter().all(|arg| {
                    arg.default
                        .as_deref()
                        .is_none_or(|default| matches!(default, Expr::Constant(_)))
                }) =>
        {
            Some(f)
        }
        _ => None,
    })
}

#[derive(PartialEq)]
enum Outcome {
    Continue,
    None,
    Other,
}
impl Outcome {
    // Reaching the end of a function returns None too.
    fn accepted(&self) -> bool {
        *self != Self::Other
    }
}

/// The builtin exception classes a `raise` in the owner can name and still
/// count as an ordinary test failure: no builtin derives from
/// `unittest.SkipTest` (or pytest's skip/xfail outcomes), and a module that
/// binds or may rebind the name drops it. `BaseException` subclasses such as
/// `SystemExit` and `KeyboardInterrupt` are not ordinary failures and are
/// absent (#18100 J2 review).
struct Raisable(Vec<&'static str>);

const FAILING_BUILTIN_EXCEPTIONS: [&str; 16] = [
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "Exception",
    "FileNotFoundError",
    "IndexError",
    "KeyError",
    "LookupError",
    "NotImplementedError",
    "OSError",
    "OverflowError",
    "PermissionError",
    "RuntimeError",
    "TypeError",
    "ValueError",
    "ZeroDivisionError",
];

impl Raisable {
    fn of(source: &str, statements: &[Stmt]) -> Self {
        let facts = ModuleBindingFacts::of(source, statements);
        Self(
            FAILING_BUILTIN_EXCEPTIONS
                .into_iter()
                .filter(|name| facts.unbound(name))
                .collect(),
        )
    }

    /// `raise <Builtin>` or `raise <Builtin>(<literal>, ..)` with no cause:
    /// a statement whose only effect is an ordinary failure. Anything else
    /// (a bare re-raise, `unittest.SkipTest`, `pytest.skip.Exception`, a
    /// local subclass, a computed argument or cause that could itself raise
    /// a skip) is not read.
    fn fails(&self, raise: &ast::StmtRaise) -> bool {
        let name = match raise.exc.as_deref() {
            Some(Expr::Name(name)) => name,
            Some(Expr::Call(call))
                if call.keywords.is_empty()
                    && call.args.iter().all(|arg| matches!(arg, Expr::Constant(_))) =>
            {
                let Expr::Name(name) = call.func.as_ref() else {
                    return false;
                };
                name
            }
            _ => return false,
        };
        raise.cause.is_none() && self.0.contains(&name.id.as_str())
    }
}

fn outcome(
    owner: &PythonOwner,
    source: &SourceText<'_>,
    raises: &Raisable,
    row: &CallRow,
    body: &[Stmt],
    depth: usize,
) -> Option<Outcome> {
    if depth > 16 {
        return None;
    }
    for stmt in body {
        match stmt {
            Stmt::Return(ret) => {
                return match ret.value.as_deref() {
                    None => Some(Outcome::None),
                    Some(Expr::Constant(c)) if matches!(c.value, Constant::None) => {
                        Some(Outcome::None)
                    }
                    Some(Expr::Constant(_)) => Some(Outcome::Other),
                    // The walk refuses every statement that could rebind a
                    // parameter, so the call's literal is the returned value.
                    Some(Expr::Name(name)) => row.bindings.get(name.id.as_str()).map(|binding| {
                        match binding.value.as_str() {
                            "None" => Outcome::None,
                            _ => Outcome::Other,
                        }
                    }),
                    _ => None,
                };
            }
            Stmt::Raise(raise) => return raises.fails(raise).then_some(Outcome::Other),
            Stmt::Pass(_) => {}
            Stmt::Expr(s) if matches!(&*s.value, Expr::Constant(_)) => {}
            Stmt::If(guard) => {
                let comparison = &*guard.test;
                let Expr::Compare(c) = comparison else {
                    return None;
                };
                // All inputs to the positive proof must be literal scalars.
                // Membership accepts a literal list/tuple of strings, and an
                // ordering accepts a number literal: the shared reader answers
                // only when the call's literal is a number too, since any
                // other operand raises TypeError (#19071). Wider operators can
                // run user code; those do not place this call.
                let ([op], [right]) = (c.ops.as_slice(), c.comparators.as_slice()) else {
                    return None;
                };
                let string = |expr: &Expr| matches!(expr, Expr::Constant(value) if matches!(value.value, Constant::Str(_)));
                let number = |expr: &Expr| matches!(expr, Expr::Constant(value) if matches!(value.value, Constant::Int(_) | Constant::Float(_)));
                let readable_operand = match (op, right) {
                    (ast::CmpOp::Eq | ast::CmpOp::NotEq, right) => string(right),
                    (
                        ast::CmpOp::Lt | ast::CmpOp::LtE | ast::CmpOp::Gt | ast::CmpOp::GtE,
                        right,
                    ) => number(right),
                    (ast::CmpOp::In | ast::CmpOp::NotIn, Expr::List(l)) => {
                        l.elts.iter().all(string)
                    }
                    (ast::CmpOp::In | ast::CmpOp::NotIn, Expr::Tuple(t)) => {
                        t.elts.iter().all(string)
                    }
                    _ => false,
                };
                if !readable_operand
                    || !matches!(&*c.left, Expr::Name(name) if row.bindings.contains_key(name.id.as_str()))
                {
                    return None;
                }
                let range = comparison.range();
                let text = source.get(std::ops::Range::<usize>::from(range))?;
                if text.contains('\\') {
                    return None;
                }
                let taken = guard_condition_holds(
                    owner,
                    text,
                    source.line_for_offset(usize::from(range.start())) - 1,
                    row,
                    &[],
                    source,
                )?;
                let result = outcome(
                    owner,
                    source,
                    raises,
                    row,
                    if taken { &guard.body } else { &guard.orelse },
                    depth + 1,
                )?;
                if result != Outcome::Continue {
                    return Some(result);
                }
            }
            _ => return None,
        }
    }
    Some(Outcome::Continue)
}
