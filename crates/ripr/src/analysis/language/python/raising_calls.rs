//! Owner calls that provably raise before the changed line (#21846).
//!
//! The guarded-arm readings say that no observed input runs a changed line,
//! so one call that may run it keeps the finding's credit. A test often pairs
//! a bad-input check with a value check:
//!
//! ```python
//! with pytest.raises(TypeError):
//!     clamp("a", 5)
//! assert clamp(4, 5) == 4
//! ```
//!
//! For an edit of `return top` under `if n > top:`, the first call is no input
//! that runs the line, though no guard reads false for it. Two closed forms
//! establish that:
//!
//! - an ordering comparison of a guard raises `TypeError` for the literals the
//!   call passes (`"a" > 5`, `None < 1`), so the guard is never taken and
//!   nothing after it runs ([`condition_raises`]);
//! - the call is the only statement of a `raises` block, or the call of the
//!   callable form (`assertRaises(TypeError, clamp, "a", 5)`), and the changed
//!   line is a `return` that cannot raise. A call that ran that line would
//!   return, and the test would fail ([`ExpectedRaises`]).
//!
//! Everything else answers "may run the line", which keeps the verdict.

use super::PythonOwner;
use super::arm_activation::{ScalarKind, scalar_kind};
use super::boundary::{CallRow, PARAMETRIZE_ROW_MARKER};
use super::expr_full_name;
use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::related_tests::PythonRelatedCandidate;
use super::sink_alignment::{dedent_python, parse_test_function_scope};
use super::source_facts::parse_module_result;
use super::source_utils::SourceText;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::{Path, PathBuf};

/// Whether `left <op> right` raises `TypeError` for two scalar literals:
/// `None` orders against nothing, and a string only against a string.
pub(super) fn ordering_raises(left: &str, op: &str, right: &str) -> bool {
    let (Some(left), Some(right)) = (scalar_kind(left), scalar_kind(right)) else {
        return false;
    };
    matches!(op, "<" | "<=" | ">" | ">=")
        && (left == ScalarKind::None
            || right == ScalarKind::None
            || (left == ScalarKind::Str) != (right == ScalarKind::Str))
}

/// The calls of the related tests that are expected to raise, for an owner
/// whose changed line returns without raising.
pub(super) struct ExpectedRaises {
    calls: Vec<ExpectedRaise>,
}

struct ExpectedRaise {
    file: PathBuf,
    line: usize,
    /// The call text of the callable form, whose row reads that text and not
    /// the source line.
    callable_call: Option<String>,
}

impl ExpectedRaises {
    /// `None` when the changed line is not a `return` that cannot raise, or
    /// when a call may still raise after running it.
    pub(super) fn read(
        owner: &PythonOwner,
        owner_source: &str,
        changed_line: usize,
        related_candidates: &[PythonRelatedCandidate<'_>],
    ) -> Option<Self> {
        if !returns_without_raising(owner, owner_source, changed_line) {
            return None;
        }
        let mut calls = Vec::new();
        for candidate in related_candidates {
            let test = candidate.test;
            if !test.body_text.contains("aises") {
                continue;
            }
            let Some((_, body)) = parse_test_function_scope(&test.body_text) else {
                continue;
            };
            let source = dedent_python(&test.body_text);
            let source = SourceText::new(&source);
            collect_raises_blocks(&body, &owner.name, &mut |callee_end, callable_start| {
                let offset = callee_end.or(callable_start).unwrap_or_default();
                let line = test.line + source.line_for_offset(offset) - 1;
                let callable_call = callable_start.and_then(|_| {
                    test.assertions
                        .iter()
                        .filter(|assertion| assertion.line == line)
                        .find_map(|assertion| assertion.callable_call.clone())
                });
                if callable_start.is_some() && callable_call.is_none() {
                    return;
                }
                calls.push(ExpectedRaise {
                    file: test.file.clone(),
                    line,
                    callable_call,
                });
            });
        }
        (!calls.is_empty()).then_some(Self { calls })
    }

    pub(super) fn contains(&self, row: &CallRow) -> bool {
        let text = row
            .text
            .split(PARAMETRIZE_ROW_MARKER)
            .next()
            .unwrap_or_default();
        self.calls.iter().any(|call| {
            call.line == row.line
                && call.file == row.file
                && call
                    .callable_call
                    .as_deref()
                    .is_none_or(|callable| callable == text)
        })
    }
}

/// Whether a decorator may stand between the call and the body: it can convert
/// an argument, retry, or raise once the body has returned.
pub(super) fn is_wrapped(owner: &PythonOwner) -> bool {
    owner
        .decorators
        .iter()
        .any(|decorator| !matches!(decorator.as_str(), "staticmethod" | "classmethod"))
}

/// Whether the changed line is a whole `return` of a literal or of an owner
/// parameter, and nothing the owner runs after it can raise: no `finally`, no
/// `with` around it, no decorator, and no coroutine or generator, whose call
/// runs no body.
fn returns_without_raising(owner: &PythonOwner, owner_source: &str, changed_line: usize) -> bool {
    if is_wrapped(owner) {
        return false;
    }
    let Some(first) = owner.start_line.checked_sub(1) else {
        return false;
    };
    let text: Vec<&str> = owner_source
        .lines()
        .skip(first)
        .take(owner.end_line.saturating_sub(first))
        .collect();
    let source = dedent_python(&text.join("\n"));
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-owner>"), &source) else {
        return false;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return false;
    };
    let mut leaves_plainly = true;
    visit_statements(&function.body, &mut |stmt| {
        leaves_plainly &= !matches!(stmt, Stmt::Delete(_));
    });
    visit_exprs_in_statements(&function.body, &mut |expr| {
        walk_expr(expr, &mut |inner| {
            leaves_plainly &= !matches!(inner, Expr::Yield(_) | Expr::YieldFrom(_));
        });
    });
    let lines = SourceText::new(&source);
    leaves_plainly
        && plain_return_at(&function.body, &|stmt| {
            first + lines.line_for_offset(usize::from(stmt.range().start())) == changed_line
        })
        .is_some_and(|value| {
            value.is_none_or(|value| {
                cannot_raise(value, &|name| {
                    owner.parameters.iter().any(|param| param.name == name)
                })
            })
        })
}

/// The value of the `return` statement that `is_changed` picks, looking only
/// through blocks that run nothing once the function returns.
fn plain_return_at<'a>(
    statements: &'a [Stmt],
    is_changed: &impl Fn(&Stmt) -> bool,
) -> Option<Option<&'a Expr>> {
    statements.iter().find_map(|stmt| match stmt {
        Stmt::Return(ret) if is_changed(stmt) => Some(ret.value.as_deref()),
        Stmt::If(branch) => plain_return_at(&branch.body, is_changed)
            .or_else(|| plain_return_at(&branch.orelse, is_changed)),
        Stmt::For(block) => plain_return_at(&block.body, is_changed)
            .or_else(|| plain_return_at(&block.orelse, is_changed)),
        Stmt::While(block) => plain_return_at(&block.body, is_changed)
            .or_else(|| plain_return_at(&block.orelse, is_changed)),
        Stmt::Match(block) => block
            .cases
            .iter()
            .find_map(|case| plain_return_at(&case.body, is_changed)),
        Stmt::Try(block) if block.finalbody.is_empty() => plain_return_at(&block.body, is_changed)
            .or_else(|| {
                block.handlers.iter().find_map(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    plain_return_at(&handler.body, is_changed)
                })
            })
            .or_else(|| plain_return_at(&block.orelse, is_changed)),
        _ => None,
    })
}

fn cannot_raise(value: &Expr, is_parameter: &impl Fn(&str) -> bool) -> bool {
    match value {
        Expr::Constant(_) => true,
        Expr::Name(name) => is_parameter(name.id.as_str()),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .all(|element| cannot_raise(element, is_parameter)),
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub)
                && matches!(
                    unary.operand.as_ref(),
                    Expr::Constant(constant)
                        if matches!(constant.value, ast::Constant::Int(_) | ast::Constant::Float(_))
                )
        }
        _ => false,
    }
}

/// Reports the end offset of the callee of each `raises` block that is one
/// call of `owner_name`, or the start offset of a callable-form assertion.
/// Only blocks that let the block's own failure out are entered: a `try` or
/// another context manager may swallow it.
fn collect_raises_blocks(
    statements: &[Stmt],
    owner_name: &str,
    report: &mut impl FnMut(Option<usize>, Option<usize>),
) {
    for stmt in statements {
        match stmt {
            Stmt::With(block) => {
                let raises = block
                    .items
                    .iter()
                    .any(|item| is_raises_call(&item.context_expr));
                if raises && let Some(end) = only_owner_call(&block.items, &block.body, owner_name)
                {
                    report(Some(end), None);
                } else if block
                    .items
                    .iter()
                    .all(|item| is_sub_test(&item.context_expr))
                {
                    collect_raises_blocks(&block.body, owner_name, report);
                }
            }
            Stmt::Expr(expr) if is_raises_call(&expr.value) => {
                report(None, Some(usize::from(expr.value.range().start())));
            }
            Stmt::If(block) => {
                collect_raises_blocks(&block.body, owner_name, report);
                collect_raises_blocks(&block.orelse, owner_name, report);
            }
            Stmt::For(block) => {
                collect_raises_blocks(&block.body, owner_name, report);
                collect_raises_blocks(&block.orelse, owner_name, report);
            }
            _ => {}
        }
    }
}

/// The callee's end offset when `body` is one statement that calls the owner
/// once, as its outermost call, and the header calls it nowhere.
fn only_owner_call(items: &[ast::WithItem], body: &[Stmt], owner_name: &str) -> Option<usize> {
    let [Stmt::Expr(statement)] = body else {
        return None;
    };
    let Expr::Call(call) = statement.value.as_ref() else {
        return None;
    };
    let calls_owner = |callee: &Expr| match callee {
        Expr::Name(name) => name.id.as_str() == owner_name,
        Expr::Attribute(attribute) => attribute.attr.as_str() == owner_name,
        _ => false,
    };
    let mut owner_calls = 0usize;
    let mut count = |expr: &Expr| {
        if matches!(expr, Expr::Call(inner) if calls_owner(&inner.func)) {
            owner_calls += 1;
        }
    };
    walk_expr(&statement.value, &mut count);
    for item in items {
        walk_expr(&item.context_expr, &mut count);
    }
    (owner_calls == 1 && calls_owner(&call.func)).then(|| usize::from(call.func.range().end()))
}

fn is_raises_call(expr: &Expr) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    expr_full_name(&call.func).is_some_and(|name| {
        matches!(
            name.as_str(),
            "pytest.raises" | "raises" | "self.assertRaises" | "self.assertRaisesRegex"
        )
    })
}

fn is_sub_test(expr: &Expr) -> bool {
    matches!(expr, Expr::Call(call)
        if expr_full_name(&call.func).is_some_and(|name| name == "self.subTest"))
}
