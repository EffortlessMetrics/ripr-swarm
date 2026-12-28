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
//! that runs the line, though no guard reads false for it. Only a call that is
//! the whole body of a `raises` block, or the call of the callable form
//! (`assertRaises(TypeError, clamp, "a", 5)`), is read: a passing test shows
//! that it raised. It stopped before the changed line when an ordering
//! comparison above the line raises `TypeError` for the literals the call
//! passes (`"a" > 5`, `None < 1`; `guard_activation.rs` finds it and
//! [`ordering_raises`] decides it).
//!
//! "The line is a plain `return`, so a call that ran it did not raise" is not
//! enough: the old line may have raised, and then the `raises` block is what
//! notices the edit.
//!
//! Everything else answers "may run the line", which keeps the verdict.

use super::PythonOwner;
use super::arm_activation::{ScalarKind, scalar_kind};
use super::boundary::{CallRow, PARAMETRIZE_ROW_MARKER};
use super::expr_full_name;
use super::module_constants::walk_expr;
use super::related_tests::PythonRelatedCandidate;
use super::sink_alignment::{dedent_python, parse_test_function_scope};
use super::source_utils::SourceText;
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::path::PathBuf;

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

/// The owner calls of the related tests that a passing test shows to raise.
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
    /// `None` when no related test holds such a call.
    pub(super) fn read(
        owner: &PythonOwner,
        related_candidates: &[PythonRelatedCandidate<'_>],
    ) -> Option<Self> {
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
                let mut read_with = |callable_call| {
                    calls.push(ExpectedRaise {
                        file: test.file.clone(),
                        line,
                        callable_call,
                    });
                };
                if callable_start.is_none() {
                    return read_with(None);
                }
                // `;` can join several such checks on the line.
                test.assertions
                    .iter()
                    .filter(|assertion| assertion.line == line && assertion.text.contains("aises"))
                    .filter_map(|assertion| assertion.callable_call.clone())
                    .for_each(|call| read_with(Some(call)));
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
/// an argument or retry. `staticmethod` and `classmethod` do not, unless the
/// module binds the name to something else.
pub(super) fn is_wrapped(owner: &PythonOwner) -> bool {
    owner.decorators.iter().any(|decorator| {
        !matches!(decorator.as_str(), "staticmethod" | "classmethod")
            || owner.unplain_decorators.contains(decorator)
            || owner
                .imports
                .iter()
                .any(|import| &import.alias == decorator)
    })
}

/// Reports the end offset of the callee of each `raises` block that is one
/// call of the owner, or the start offset of a callable-form assertion.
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
            "pytest.raises" | "self.assertRaises" | "self.assertRaisesRegex"
        )
    })
}
