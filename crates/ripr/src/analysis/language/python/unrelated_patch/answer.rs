//! Whether a test reads the owner's answer beside nothing a patch could have
//! changed (#21999).
//!
//! The owner never runs the patched name, but the test may:
//! `patch("demo.greet", return_value=words(10))` makes
//! `assert words(10) == demo.greet()` hold for any `words`, and
//! `if demo.ready(): assert words(10) == 1` may never assert. Following what
//! the test runs has no end, so this read allows little: every expression that
//! holds the answer is built from literals, value builtins and the test
//! framework's own checks, no branch stands around it, and nothing that could
//! end or skip the test runs before it: a helper may skip on a patched name.

use super::own_file::{BUILTINS, VALUE_METHODS, every_expr, every_part};
use super::{PythonOwner, PythonTest, expr_full_name, mock_kind};
use rustpython_parser::ast::{ExceptHandler, Expr, ExprContext, Keyword, Stmt};
use std::collections::BTreeSet;

/// Calls that end or skip a test.
const EXITS: &[&str] = &[
    "abort",
    "exit",
    "fail",
    "importorskip",
    "skip",
    "skipTest",
    "xfail",
];

/// Whether `body` reads the answer of `owner` alone. `targets` are the dotted
/// names the test patches.
pub(super) fn read_alone(
    owner: &PythonOwner,
    test: &PythonTest,
    body: &[Stmt],
    targets: &[String],
) -> bool {
    let mut leaves = false;
    let mut rebound: BTreeSet<String> = test
        .imports
        .iter()
        .filter(|import| import.source_module != "pytest")
        .map(|import| import.alias.clone())
        .collect();
    every_expr(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.ctx != ExprContext::Load
        {
            rebound.insert(name.id.to_string());
        }
        leaves |= matches!(expr, Expr::Call(call)
        if expr_full_name(&call.func).is_some_and(|name| {
            name.rsplit('.').next().is_some_and(|last| EXITS.contains(&last))
        }));
    });
    let body = match body {
        [Stmt::FunctionDef(test)] => &test.body,
        [Stmt::AsyncFunctionDef(test)] => &test.body,
        _ => body,
    };
    let mut answer = Answer {
        owner: &owner.name,
        patched: targets
            .iter()
            .filter_map(|target| target.rsplit('.').next())
            .collect(),
        rebound,
        locals: BTreeSet::new(),
        ran_other_code: false,
    };
    !leaves && answer.block(body)
}

struct Answer<'a> {
    owner: &'a str,
    patched: BTreeSet<&'a str>,
    /// Names the test's file or body binds, so not builtins.
    rebound: BTreeSet<String>,
    /// Locals set from an expression that holds the answer.
    locals: BTreeSet<String>,
    /// Whether a call that may end the test has run.
    ran_other_code: bool,
}

impl Answer<'_> {
    fn block(&mut self, body: &[Stmt]) -> bool {
        body.iter().all(|stmt| {
            let held = self.held_in(stmt);
            if held && self.ran_other_code {
                return false;
            }
            let reads = self.statement(stmt);
            self.ran_other_code |= !held && self.runs_other_code(stmt);
            reads
        })
    }

    fn statement(&mut self, stmt: &Stmt) -> bool {
        match stmt {
            Stmt::Expr(node) => self.beside_nothing(&node.value),
            // The message is read only once the check has said no.
            Stmt::Assert(node) => self.beside_nothing(&node.test),
            Stmt::Assign(node) => match node.targets.as_slice() {
                [target] => self.assign(target, &node.value),
                targets => {
                    !self.holds(&node.value) && !targets.iter().any(|target| self.holds(target))
                }
            },
            Stmt::AnnAssign(node) => match &node.value {
                Some(value) => self.assign(&node.target, value),
                None => true,
            },
            Stmt::With(node) => {
                let held = node.body.iter().any(|stmt| self.held_in(stmt));
                node.items.iter().all(|item| {
                    !self.holds(&item.context_expr)
                        && !item
                            .optional_vars
                            .as_deref()
                            .is_some_and(|name| self.holds(name))
                        && (!held || lets_checks_through(&item.context_expr))
                }) && self.block(&node.body)
            }
            Stmt::Pass(_) | Stmt::Import(_) | Stmt::ImportFrom(_) => true,
            Stmt::Return(_) | Stmt::Raise(_) => false,
            other => !self.held_in(other) && !may_leave(other),
        }
    }

    fn assign(&mut self, target: &Expr, value: &Expr) -> bool {
        if !self.holds(value) {
            // The local no longer has the answer, or never did.
            return !self.holds(target);
        }
        let Expr::Name(name) = target else {
            return false;
        };
        let plain = self.plain(value);
        self.locals.insert(name.id.to_string());
        plain
    }

    fn beside_nothing(&self, expr: &Expr) -> bool {
        !self.holds(expr) || self.plain(expr)
    }

    fn holds(&self, expr: &Expr) -> bool {
        let mut holds = false;
        every_part(expr, &mut |part| holds |= self.is_answer_name(part));
        holds
    }

    fn held_in(&self, stmt: &Stmt) -> bool {
        let mut held = false;
        every_expr(std::slice::from_ref(stmt), &mut |expr| {
            held |= self.is_answer_name(expr);
        });
        held
    }

    /// Whether `stmt` calls anything but a patch, a mock, `monkeypatch`, a
    /// builtin or a check of the framework.
    fn runs_other_code(&self, stmt: &Stmt) -> bool {
        let mut other = false;
        every_expr(std::slice::from_ref(stmt), &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            other |= !match call.func.as_ref() {
                // `patch(...).start()`
                Expr::Attribute(node) if node.attr.as_str() == "start" => {
                    matches!(node.value.as_ref(), Expr::Call(_))
                }
                callee => {
                    let name = expr_full_name(callee).unwrap_or_default();
                    mock_kind(&name).is_some()
                        || lets_checks_through(expr)
                        || name.starts_with("monkeypatch.")
                        || matches!(
                            name.rsplit('.').next(),
                            Some("Mock" | "MagicMock" | "AsyncMock")
                        )
                        || self.plain_callee(callee)
                }
            };
        });
        other
    }

    fn is_builtin(&self, name: &str) -> bool {
        BUILTINS.contains(&name) && !self.rebound.contains(name) && !self.patched.contains(name)
    }

    fn is_answer_name(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Name(node) => {
                node.id.as_str() == self.owner || self.locals.contains(node.id.as_str())
            }
            Expr::Attribute(node) => node.attr.as_str() == self.owner,
            _ => false,
        }
    }

    /// Whether `expr` reads only the answer, literals and value builtins.
    fn plain(&self, expr: &Expr) -> bool {
        let all = |exprs: &[Expr]| exprs.iter().all(|expr| self.plain(expr));
        match expr {
            Expr::Constant(_) => true,
            Expr::Name(node) => {
                self.locals.contains(node.id.as_str()) || self.is_builtin(node.id.as_str())
            }
            Expr::UnaryOp(node) => self.plain(&node.operand),
            Expr::BinOp(node) => self.plain(&node.left) && self.plain(&node.right),
            Expr::BoolOp(node) => all(&node.values),
            Expr::Compare(node) => self.plain(&node.left) && all(&node.comparators),
            Expr::List(node) => all(&node.elts),
            Expr::Tuple(node) => all(&node.elts),
            Expr::Set(node) => all(&node.elts),
            Expr::Dict(node) => {
                node.keys.iter().flatten().all(|key| self.plain(key)) && all(&node.values)
            }
            Expr::Subscript(node) => self.plain(&node.value) && self.plain(&node.slice),
            Expr::Slice(node) => [&node.lower, &node.upper, &node.step]
                .into_iter()
                .flatten()
                .all(|part| self.plain(part)),
            Expr::JoinedStr(node) => all(&node.values),
            Expr::FormattedValue(node) => self.plain(&node.value),
            Expr::Call(call) => {
                self.plain_callee(&call.func)
                    && all(&call.args)
                    && self.plain_keywords(&call.keywords)
            }
            _ => false,
        }
    }

    fn plain_keywords(&self, keywords: &[Keyword]) -> bool {
        keywords.iter().all(|keyword| self.plain(&keyword.value))
    }

    /// The owner, a value builtin, a method of a plain value, or a check of
    /// `unittest` or pytest. A patched name is none of these.
    fn plain_callee(&self, callee: &Expr) -> bool {
        let last = match callee {
            Expr::Name(node) => node.id.as_str(),
            Expr::Attribute(node) => node.attr.as_str(),
            _ => return false,
        };
        if self.patched.contains(last) {
            return false;
        }
        if last == self.owner {
            return true;
        }
        match callee {
            Expr::Name(_) => {
                (last == "approx" && !self.rebound.contains(last)) || self.is_builtin(last)
            }
            Expr::Attribute(node) => match node.value.as_ref() {
                Expr::Name(receiver) if receiver.id.as_str() == "self" => {
                    last.starts_with("assert")
                }
                Expr::Name(receiver) if receiver.id.as_str() == "pytest" => last == "approx",
                value => VALUE_METHODS.contains(&last) && self.plain(value),
            },
            _ => false,
        }
    }
}

/// Whether a `with` over this value leaves a failed check alone: a patch, or
/// the frameworks' own. Any other may swallow it.
fn lets_checks_through(context: &Expr) -> bool {
    matches!(context, Expr::Call(call) if expr_full_name(&call.func).is_some_and(|name| {
        mock_kind(&name).is_some()
            || matches!(name.as_str(), "pytest.raises" | "self.assertRaises" | "self.subTest")
    }))
}

/// Whether a compound statement may end the test before what follows it. A
/// nested definition's own exits do not.
fn may_leave(stmt: &Stmt) -> bool {
    let any = |body: &[Stmt]| body.iter().any(may_leave);
    match stmt {
        Stmt::Return(_) | Stmt::Raise(_) => true,
        Stmt::If(node) => any(&node.body) || any(&node.orelse),
        Stmt::While(node) => any(&node.body) || any(&node.orelse),
        Stmt::For(node) => any(&node.body) || any(&node.orelse),
        Stmt::AsyncFor(node) => any(&node.body) || any(&node.orelse),
        Stmt::With(node) => any(&node.body),
        Stmt::AsyncWith(node) => any(&node.body),
        Stmt::Try(node) => {
            any(&node.body)
                || any(&node.orelse)
                || any(&node.finalbody)
                || node
                    .handlers
                    .iter()
                    .any(|ExceptHandler::ExceptHandler(handler)| any(&handler.body))
        }
        Stmt::TryStar(_) => true,
        Stmt::Match(node) => node.cases.iter().any(|case| any(&case.body)),
        _ => false,
    }
}
