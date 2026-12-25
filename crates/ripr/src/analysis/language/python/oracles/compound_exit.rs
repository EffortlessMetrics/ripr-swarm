//! #20209: a compound statement of a test body that always leaves the
//! test, so the statements after it never run.
//!
//! ```python
//! def test_edge():
//!     with open("/dev/null"):
//!         return
//!     assert clamp(-1) == "low"   # never runs
//! ```
//!
//! A direct `return`, `raise` or test-framework skip or fail already ends a
//! block. This reads the compound statements around one:
//!
//! - a `with` whose body always leaves through managers known not to
//!   swallow an exception (`open(..)`). Through any other manager (such as
//!   `contextlib.suppress(..)` or `pytest.raises`) only a `return` that
//!   opens the body counts, since a statement before it may raise into the
//!   manager;
//! - a `try` whose `finally` always leaves, or whose body always leaves
//!   when no handler can resume it: there are no handlers, every handler
//!   leaves too, the body opens with a bare `return` that cannot raise, or
//!   the body opens with a pytest outcome (`pytest.skip`, outside the
//!   `Exception` family) and every handler names builtin `Exception`-family
//!   types only (`except OSError:`). "Opens" also reads through a literal
//!   `if` or loop whose own body opens that way;
//! - `while` on a true literal with no `break` of its own, which never
//!   falls through;
//! - a `for` over a non-empty literal whose body always leaves, with no
//!   `break` or `continue` of its own;
//! - nested inside those, an `if` whose taken arm always leaves (the
//!   condition read by [`literal_truth`]), or whose arms all leave.
//!
//! A top-level `if` of the test body is left to `taken_exit`, which names
//! the exit in the repair card. A process exit (`sys.exit`) does not count,
//! since tests often stub it to return. Anything not read here keeps its
//! statements live.

use super::{constant_truth, expr_full_name};
use rustpython_parser::ast::{self, Constant, Expr, Stmt};

/// How a suite leaves the test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    /// `return`: no context manager or handler can resume after it.
    Return,
    /// A pytest outcome (`pytest.skip`, `pytest.fail`, `pytest.xfail`): an
    /// exception outside the `Exception` family, so a handler of only
    /// builtin `Exception` types does not catch it.
    Outcome,
    /// Any other exception: a handler or a context manager may swallow it.
    Raise,
}

/// Whether `stmt`, a compound statement of a test body other than an `if`,
/// always leaves the test.
pub(in super::super) fn compound_statement_leaves(stmt: &Stmt) -> bool {
    !matches!(stmt, Stmt::If(_)) && statement_leaves(stmt).is_some()
}

/// The truth of a condition written only with literals: a constant, or one
/// comparison of two int or str literals (`1 == 1`, `"a" != "b"`).
pub(in super::super) fn literal_truth(expr: &Expr) -> Option<bool> {
    if let Some(truth) = constant_truth(expr) {
        return Some(truth);
    }
    let Expr::Compare(compare) = expr else {
        return None;
    };
    let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    let ordering = match (literal(&compare.left)?, literal(right)?) {
        (Constant::Int(left), Constant::Int(right)) => left.cmp(right),
        (Constant::Str(left), Constant::Str(right)) => left.cmp(right),
        _ => return None,
    };
    Some(match op {
        ast::CmpOp::Eq => ordering.is_eq(),
        ast::CmpOp::NotEq => ordering.is_ne(),
        ast::CmpOp::Lt => ordering.is_lt(),
        ast::CmpOp::LtE => ordering.is_le(),
        ast::CmpOp::Gt => ordering.is_gt(),
        ast::CmpOp::GtE => ordering.is_ge(),
        _ => return None,
    })
}

fn literal(expr: &Expr) -> Option<&Constant> {
    match expr {
        Expr::Constant(constant) => Some(&constant.value),
        _ => None,
    }
}

/// How a statement list leaves the test, if every path through it does. A
/// `break` or `continue` reached first leaves only the enclosing loop.
fn suite_leaves(stmts: &[Stmt]) -> Option<Leave> {
    for stmt in stmts {
        if matches!(stmt, Stmt::Break(_) | Stmt::Continue(_)) {
            return None;
        }
        if let Some(leave) = statement_leaves(stmt) {
            return Some(leave);
        }
    }
    None
}

fn statement_leaves(stmt: &Stmt) -> Option<Leave> {
    match stmt {
        Stmt::Return(_) => Some(Leave::Return),
        Stmt::Raise(_) => Some(Leave::Raise),
        Stmt::Expr(expr) => match expr.value.as_ref() {
            Expr::Call(call) => match expr_full_name(call.func.as_ref())?.as_str() {
                "pytest.skip" | "pytest.fail" | "pytest.xfail" => Some(Leave::Outcome),
                "self.skipTest" | "self.fail" => Some(Leave::Raise),
                _ => None,
            },
            _ => None,
        },
        Stmt::If(stmt) => match literal_truth(&stmt.test) {
            Some(true) => suite_leaves(&stmt.body),
            Some(false) => suite_leaves(&stmt.orelse),
            None => worst(suite_leaves(&stmt.body)?, suite_leaves(&stmt.orelse)?).into(),
        },
        Stmt::With(stmt) => with_leaves(&stmt.items, &stmt.body),
        Stmt::AsyncWith(stmt) => with_leaves(&stmt.items, &stmt.body),
        Stmt::Try(stmt) => try_leaves(&stmt.body, &stmt.handlers, &stmt.finalbody),
        Stmt::TryStar(stmt) => try_leaves(&stmt.body, &stmt.handlers, &stmt.finalbody),
        Stmt::While(stmt) => (literal_truth(&stmt.test) == Some(true)
            && !exits_loop(&stmt.body, false))
        .then(|| suite_leaves(&stmt.body).unwrap_or(Leave::Raise)),
        Stmt::For(stmt) => for_leaves(&stmt.iter, &stmt.body),
        Stmt::AsyncFor(stmt) => for_leaves(&stmt.iter, &stmt.body),
        _ => None,
    }
}

/// The leave of two paths a swallowing manager or handler is likelier to
/// resume: `Raise` over `Outcome` over `Return`.
fn worst(left: Leave, right: Leave) -> Leave {
    let rank = |leave| match leave {
        Leave::Return => 0,
        Leave::Outcome => 1,
        Leave::Raise => 2,
    };
    if rank(left) >= rank(right) {
        left
    } else {
        right
    }
}

fn with_leaves(items: &[ast::WithItem], body: &[Stmt]) -> Option<Leave> {
    let leave = suite_leaves(body)?;
    if items
        .iter()
        .all(|item| keeps_exceptions(&item.context_expr))
    {
        return Some(leave);
    }
    // Another manager may swallow an exception raised before the `return`
    // (`contextlib.suppress(ValueError)` around `clamp(-1); return`), so
    // only a `return` that opens the body leaves through it. With a second
    // manager or an unpacking target, entering the body can itself raise
    // into the first manager, so only one manager bound to at most a plain
    // name counts.
    let [item] = items else {
        return None;
    };
    (item
        .optional_vars
        .as_deref()
        .is_none_or(|target| matches!(target, Expr::Name(_)))
        && opening_leave(body) == Some(Leave::Return))
    .then_some(Leave::Return)
}

/// How `stmts` leaves when its first statement leaves before anything can
/// raise: a `return` of nothing or a literal; a pytest outcome with literal
/// positional and named arguments; a `raise`; or a literal `if`, a `while`
/// on a true literal or a `for` of one plain name over a non-empty literal
/// whose own body opens that way. A name could be unbound and an unpacking
/// target could fail, so neither counts. A handler or manager that resumes after an exception can then
/// never run.
fn opening_leave(stmts: &[Stmt]) -> Option<Leave> {
    match stmts.first()? {
        Stmt::Return(ret)
            if ret
                .value
                .as_deref()
                .is_none_or(|value| matches!(value, Expr::Constant(_))) =>
        {
            Some(Leave::Return)
        }
        Stmt::Raise(_) => Some(Leave::Raise),
        Stmt::Expr(expr) => match expr.value.as_ref() {
            Expr::Call(call)
                if call.args.iter().all(|arg| matches!(arg, Expr::Constant(_)))
                    && call.keywords.iter().all(|keyword| {
                        keyword.arg.is_some() && matches!(keyword.value, Expr::Constant(_))
                    }) =>
            {
                match expr_full_name(call.func.as_ref())?.as_str() {
                    "pytest.skip" | "pytest.fail" | "pytest.xfail" => Some(Leave::Outcome),
                    _ => None,
                }
            }
            _ => None,
        },
        Stmt::If(stmt) => match literal_truth(&stmt.test)? {
            true => opening_leave(&stmt.body),
            false => opening_leave(&stmt.orelse),
        },
        Stmt::While(stmt)
            if literal_truth(&stmt.test) == Some(true) && !exits_loop(&stmt.body, false) =>
        {
            opening_leave(&stmt.body)
        }
        Stmt::For(stmt)
            if matches!(stmt.target.as_ref(), Expr::Name(_))
                && iterates_something(&stmt.iter)
                && !exits_loop(&stmt.body, true) =>
        {
            opening_leave(&stmt.body)
        }
        _ => None,
    }
}

/// A context manager known to let an exception from its body propagate.
fn keeps_exceptions(manager: &Expr) -> bool {
    matches!(
        manager,
        Expr::Call(call) if expr_full_name(call.func.as_ref())
            .is_some_and(|name| matches!(name.as_str(), "open" | "io.open"))
    )
}

fn try_leaves(body: &[Stmt], handlers: &[ast::ExceptHandler], finalbody: &[Stmt]) -> Option<Leave> {
    // A `break` or `continue` in `finally` cancels a pending exit.
    if exits_loop(finalbody, true) {
        return None;
    }
    if let Some(leave) = suite_leaves(finalbody) {
        return Some(leave);
    }
    let body_leave = suite_leaves(body)?;
    if handlers.is_empty() {
        return Some(body_leave);
    }
    let handler_leaves = handlers
        .iter()
        .map(|ast::ExceptHandler::ExceptHandler(handler)| suite_leaves(&handler.body))
        .collect::<Option<Vec<Leave>>>();
    if let Some(handler_leaves) = handler_leaves {
        return Some(handler_leaves.into_iter().fold(body_leave, worst));
    }
    // A statement before the outcome may raise into a handler that resumes
    // (`clamp(-1); pytest.fail(..)` under `except ValueError: pass`), so
    // the outcome must open the body.
    if body_leave == Leave::Outcome
        && opening_leave(body) == Some(Leave::Outcome)
        && handlers
            .iter()
            .all(|ast::ExceptHandler::ExceptHandler(handler)| {
                handler.type_.as_deref().is_some_and(names_exception_types)
            })
    {
        return Some(Leave::Outcome);
    }
    // A `return` opening the body cannot raise, so no handler runs.
    (opening_leave(body) == Some(Leave::Return)).then_some(Leave::Return)
}

/// Builtin exception types of the `Exception` family, which do not catch a
/// pytest outcome.
const EXCEPTION_FAMILY: [&str; 24] = [
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "EOFError",
    "Exception",
    "FileExistsError",
    "FileNotFoundError",
    "IOError",
    "ImportError",
    "IndexError",
    "KeyError",
    "LookupError",
    "ModuleNotFoundError",
    "NameError",
    "NotImplementedError",
    "OSError",
    "OverflowError",
    "PermissionError",
    "RuntimeError",
    "StopIteration",
    "TimeoutError",
    "TypeError",
    "UnicodeError",
    "ValueError",
];

/// A handler type of only builtin `Exception`-family names, alone or in a
/// tuple.
fn names_exception_types(kind: &Expr) -> bool {
    match kind {
        Expr::Name(name) => EXCEPTION_FAMILY.contains(&name.id.as_str()),
        Expr::Tuple(tuple) => {
            !tuple.elts.is_empty() && tuple.elts.iter().all(names_exception_types)
        }
        _ => false,
    }
}

fn for_leaves(iter: &Expr, body: &[Stmt]) -> Option<Leave> {
    if !iterates_something(iter) || exits_loop(body, true) {
        return None;
    }
    suite_leaves(body)
}

/// A literal iterable with at least one element.
fn iterates_something(iter: &Expr) -> bool {
    let elements =
        |elts: &[Expr]| !elts.is_empty() && !elts.iter().any(|elt| matches!(elt, Expr::Starred(_)));
    match iter {
        Expr::List(list) => elements(&list.elts),
        Expr::Tuple(tuple) => elements(&tuple.elts),
        Expr::Set(set) => elements(&set.elts),
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(text) => !text.is_empty(),
            Constant::Bytes(bytes) => !bytes.is_empty(),
            _ => false,
        },
        _ => false,
    }
}

/// Whether `suite` holds a `break` (or, with `continue_too`, a `continue`)
/// of the loop it belongs to: nested loops and definitions keep their own.
fn exits_loop(suite: &[Stmt], continue_too: bool) -> bool {
    suite.iter().any(|stmt| match stmt {
        Stmt::Break(_) => true,
        Stmt::Continue(_) => continue_too,
        Stmt::For(stmt) => exits_loop(&stmt.orelse, continue_too),
        Stmt::AsyncFor(stmt) => exits_loop(&stmt.orelse, continue_too),
        Stmt::While(stmt) => exits_loop(&stmt.orelse, continue_too),
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => false,
        Stmt::If(stmt) => {
            exits_loop(&stmt.body, continue_too) || exits_loop(&stmt.orelse, continue_too)
        }
        Stmt::With(stmt) => exits_loop(&stmt.body, continue_too),
        Stmt::AsyncWith(stmt) => exits_loop(&stmt.body, continue_too),
        Stmt::Try(stmt) => try_exits_loop(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            continue_too,
        ),
        Stmt::TryStar(stmt) => try_exits_loop(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            continue_too,
        ),
        Stmt::Match(stmt) => stmt
            .cases
            .iter()
            .any(|case| exits_loop(&case.body, continue_too)),
        _ => false,
    })
}

fn try_exits_loop(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    continue_too: bool,
) -> bool {
    exits_loop(body, continue_too)
        || handlers
            .iter()
            .any(|ast::ExceptHandler::ExceptHandler(handler)| {
                exits_loop(&handler.body, continue_too)
            })
        || exits_loop(orelse, continue_too)
        || exits_loop(finalbody, continue_too)
}

#[cfg(test)]
mod tests;
