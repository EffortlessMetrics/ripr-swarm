//! Whether every way out of a function body returns a `bool` (#21717).
//!
//! `if n > 5: return True` followed by `return False` gives a `bool` as surely
//! as `return n > 5` does. A path that runs off the end gives `None`, which
//! `assert not f(x)` accepts too, so one such path refuses the function.

use rustpython_parser::ast::{self, Expr, Stmt};

/// Whether each `return` of `body` passes `is_bool` and no path falls through.
/// The caller has refused generators.
pub(super) fn every_return_is_bool(body: &[Stmt], is_bool: &dyn Fn(&Expr) -> bool) -> bool {
    never_falls_through(body) && returns_only(body, is_bool)
}

/// Whether control always leaves `body` by a `return` or a `raise`. Only forms
/// that show it at once are read: a loop, a `match` and a `with`, whose manager
/// may swallow an exception, count as passed.
fn never_falls_through(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::Return(_) | Stmt::Raise(_) => true,
        Stmt::If(branch) => {
            never_falls_through(&branch.body) && never_falls_through(&branch.orelse)
        }
        Stmt::Try(attempt) => {
            never_falls_through(&attempt.finalbody)
                || (never_falls_through(&attempt.body) || never_falls_through(&attempt.orelse))
                    && attempt.handlers.iter().all(|handler| {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        never_falls_through(&handler.body)
                    })
        }
        _ => false,
    })
}

/// Whether every `return` in `body` passes `is_bool`, at any depth outside a
/// nested function or class, whose `return` is its own.
fn returns_only(body: &[Stmt], is_bool: &dyn Fn(&Expr) -> bool) -> bool {
    let nested = |body: &[Stmt]| returns_only(body, is_bool);
    let attempt =
        |body: &[Stmt], handlers: &[ast::ExceptHandler], orelse: &[Stmt], last: &[Stmt]| {
            nested(body)
                && nested(orelse)
                && nested(last)
                && handlers.iter().all(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    nested(&handler.body)
                })
        };
    body.iter().all(|stmt| match stmt {
        Stmt::Return(value) => value.value.as_deref().is_some_and(is_bool),
        Stmt::If(stmt) => nested(&stmt.body) && nested(&stmt.orelse),
        Stmt::For(stmt) => nested(&stmt.body) && nested(&stmt.orelse),
        Stmt::AsyncFor(stmt) => nested(&stmt.body) && nested(&stmt.orelse),
        Stmt::While(stmt) => nested(&stmt.body) && nested(&stmt.orelse),
        Stmt::With(stmt) => nested(&stmt.body),
        Stmt::AsyncWith(stmt) => nested(&stmt.body),
        Stmt::Match(stmt) => stmt.cases.iter().all(|case| nested(&case.body)),
        Stmt::Try(stmt) => attempt(&stmt.body, &stmt.handlers, &stmt.orelse, &stmt.finalbody),
        Stmt::TryStar(stmt) => attempt(&stmt.body, &stmt.handlers, &stmt.orelse, &stmt.finalbody),
        _ => true,
    })
}
