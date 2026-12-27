//! Whether a test reads the owner's answer beside nothing a patch could have
//! changed (#21999).
//!
//! The owner never runs the patched name, but the test may:
//! `patch("demo.greet", return_value=words(10))` makes
//! `assert words(10) == demo.greet()` hold for any `words`, and a helper may
//! skip the test when `demo.greet()` is empty. Following what the test runs
//! has no end, so this read lists what it allows. Every expression that holds
//! the answer is built from literals, value builtins and the frameworks' own
//! checks. From the first patch until the answer is last read, the test does
//! nothing else but set up patches from values that run no code. What it does
//! before the first patch, no patch can change.

use super::own_file::{BUILTINS, VALUE_METHODS, every_expr, every_part};
use super::{MockKind, PythonOwner, PythonTest, expr_full_name, mock_kind};
use crate::analysis::language::python::PythonImport;
use crate::analysis::language::python::module_constants::visit_statements;
use rustpython_parser::ast::{Expr, ExprCall, ExprContext, Stmt, WithItem};
use std::collections::BTreeSet;

/// The checks of `unittest.TestCase` that compare values.
const CHECKS: &[&str] = &[
    "assertAlmostEqual",
    "assertCountEqual",
    "assertDictEqual",
    "assertEqual",
    "assertFalse",
    "assertGreater",
    "assertGreaterEqual",
    "assertIn",
    "assertIs",
    "assertIsInstance",
    "assertIsNone",
    "assertIsNot",
    "assertIsNotNone",
    "assertLess",
    "assertLessEqual",
    "assertListEqual",
    "assertMultiLineEqual",
    "assertNotAlmostEqual",
    "assertNotEqual",
    "assertNotIn",
    "assertNotIsInstance",
    "assertNotRegex",
    "assertRegex",
    "assertSequenceEqual",
    "assertSetEqual",
    "assertTrue",
    "assertTupleEqual",
];

/// Whether `body` reads the answer of `owner` alone. `targets` are the dotted
/// names the test patches.
pub(super) fn read_alone(
    owner: &PythonOwner,
    test: &PythonTest,
    body: &[Stmt],
    targets: &[String],
) -> bool {
    let mut rebound: BTreeSet<String> = test.fixtures.iter().cloned().collect();
    every_expr(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.ctx != ExprContext::Load
        {
            rebound.insert(name.id.to_string());
        }
    });
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::FunctionDef(node) => {
            rebound.insert(node.name.to_string());
        }
        Stmt::AsyncFunctionDef(node) => {
            rebound.insert(node.name.to_string());
        }
        Stmt::ClassDef(node) => {
            rebound.insert(node.name.to_string());
        }
        _ => {}
    });
    if !one_spelling(&owner.name, body) {
        return false;
    }
    let body = match body {
        [Stmt::FunctionDef(test)] => &test.body,
        [Stmt::AsyncFunctionDef(test)] => &test.body,
        _ => body,
    };
    Answer {
        owner: &owner.name,
        imports: &test.imports,
        patched: targets
            .iter()
            .filter_map(|target| target.rsplit('.').next())
            .collect(),
        approx: test
            .imports
            .iter()
            .any(|import| import.alias == "approx" && import.source_module == "pytest"),
        rebound,
        mocks: test.fixtures.iter().cloned().collect(),
        locals: BTreeSet::new(),
        patching: false,
        steered: false,
    }
    .block(body)
}

/// Whether every call that shares the owner's name is spelled one way. In
/// `demo.words(10) + other.words(0)`, one of them is another function.
fn one_spelling(owner: &str, body: &[Stmt]) -> bool {
    let mut spelled: BTreeSet<Option<String>> = BTreeSet::new();
    every_expr(body, &mut |expr| {
        if let Expr::Call(call) = expr {
            let name = expr_full_name(&call.func);
            let shares = match call.func.as_ref() {
                Expr::Name(node) => node.id.as_str() == owner,
                Expr::Attribute(node) => node.attr.as_str() == owner,
                _ => false,
            };
            if shares {
                spelled.insert(name);
            }
        }
    });
    spelled.len() <= 1
}

struct Answer<'a> {
    owner: &'a str,
    imports: &'a [PythonImport],
    patched: BTreeSet<&'a str>,
    /// Whether the file imports `approx` from pytest.
    approx: bool,
    /// Names the test binds, so neither builtins nor the file's imports.
    rebound: BTreeSet<String>,
    /// Names that hold a mock, or a parameter that may hold one.
    mocks: BTreeSet<String>,
    /// Locals set from an expression that holds the answer.
    locals: BTreeSet<String>,
    /// Whether a patch may be in place.
    patching: bool,
    /// Whether code that a patch can change has run.
    steered: bool,
}

impl Answer<'_> {
    fn block(&mut self, body: &[Stmt]) -> bool {
        body.iter().all(|stmt| self.statement(stmt))
    }

    fn statement(&mut self, stmt: &Stmt) -> bool {
        let held = self.held_in(stmt);
        if held && self.steered {
            return false;
        }
        self.patching |= patches(stmt);
        if let Stmt::With(node) = stmt
            && (held || self.patching)
        {
            let mut awaits_error = false;
            for item in &node.items {
                if self.item_holds(item) {
                    return false;
                }
                awaits_error |= awaits_an_error(&item.context_expr);
                if let Some(Expr::Name(name)) = item.optional_vars.as_deref() {
                    self.mocks.insert(name.id.to_string());
                }
                self.steered |= !self.quiet_context(&item.context_expr)
                    || item
                        .optional_vars
                        .as_deref()
                        .is_some_and(|name| !matches!(name, Expr::Name(_)));
            }
            // An error frame decides when it closes, so what its body runs after
            // the answer can still skip the test.
            return !(held && self.steered)
                && self.block(&node.body)
                && !(held && awaits_error && self.steered);
        }
        if held {
            return self.reads(stmt);
        }
        self.steered |= self.patching && !self.quiet(stmt);
        if let Stmt::Assign(node) = stmt {
            let mock =
                matches!(node.value.as_ref(), Expr::Call(_)) && self.quiet_value(&node.value);
            for target in &node.targets {
                if let Expr::Name(name) = target {
                    if mock {
                        self.mocks.insert(name.id.to_string());
                    } else {
                        self.mocks.remove(name.id.as_str());
                    }
                }
            }
        }
        true
    }

    /// Whether `stmt`, which holds the answer, reads it beside literals.
    fn reads(&mut self, stmt: &Stmt) -> bool {
        match stmt {
            Stmt::Expr(node) => self.plain(&node.value),
            // A message can skip the test once the check has said no.
            Stmt::Assert(node) => {
                self.plain(&node.test) && node.msg.as_deref().is_none_or(|msg| self.plain(msg))
            }
            Stmt::Assign(node) => match node.targets.as_slice() {
                [Expr::Name(target)] => self.keep(&target.id, &node.value),
                _ => false,
            },
            Stmt::AnnAssign(node) => match (node.target.as_ref(), &node.value) {
                (Expr::Name(target), Some(value)) => self.keep(&target.id, value),
                _ => false,
            },
            _ => false,
        }
    }

    fn keep(&mut self, local: &str, value: &Expr) -> bool {
        let plain = self.holds(value) && self.plain(value);
        self.locals.insert(local.to_owned());
        plain
    }

    fn item_holds(&self, item: &WithItem) -> bool {
        self.holds(&item.context_expr)
            || item
                .optional_vars
                .as_deref()
                .is_some_and(|name| self.holds(name))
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

    fn is_answer_name(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Name(node) => {
                node.id.as_str() == self.owner || self.locals.contains(node.id.as_str())
            }
            Expr::Attribute(node) => node.attr.as_str() == self.owner,
            _ => false,
        }
    }

    fn is_builtin(&self, name: &str) -> bool {
        BUILTINS.contains(&name)
            && !self.rebound.contains(name)
            && !self.patched.contains(name)
            && !self.imports.iter().any(|import| import.alias == name)
    }

    /// Whether `expr` is a name the file imports, or a dotted name that starts
    /// at one, and the test leaves it alone.
    fn is_imported(&self, expr: &Expr) -> bool {
        expr_full_name(expr).is_some_and(|dotted| {
            let root = dotted.split('.').next();
            root.is_some_and(|root| !self.rebound.contains(root))
                && self
                    .imports
                    .iter()
                    .any(|import| import.alias.split('.').next() == root)
        })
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
            Expr::FormattedValue(node) => {
                self.plain(&node.value)
                    && node
                        .format_spec
                        .as_deref()
                        .is_none_or(|spec| self.plain(spec))
            }
            Expr::Call(call) => {
                self.plain_callee(&call.func)
                    && all(&call.args)
                    && call.keywords.iter().all(|word| self.plain(&word.value))
            }
            _ => false,
        }
    }

    /// The owner, a value builtin, a method of a plain value, or a check of
    /// `unittest` or pytest. A patched name is none of these.
    fn plain_callee(&self, callee: &Expr) -> bool {
        match callee {
            Expr::Name(node) => {
                let name = node.id.as_str();
                (name == self.owner && !self.rebound.contains(name))
                    || (name == "approx"
                        && self.approx
                        && !self.rebound.contains(name)
                        && !self.patched.contains(name))
                    || self.is_builtin(name)
            }
            Expr::Attribute(node) => {
                let name = node.attr.as_str();
                if name == self.owner {
                    return self.is_imported(&node.value);
                }
                !self.patched.contains(name)
                    && match node.value.as_ref() {
                        Expr::Name(on) if on.id.as_str() == "self" => CHECKS.contains(&name),
                        Expr::Name(on) if on.id.as_str() == "pytest" => {
                            name == "approx" && self.is_imported(&node.value)
                        }
                        value => VALUE_METHODS.contains(&name) && self.plain(value),
                    }
            }
            _ => false,
        }
    }

    /// A patch, or a frame of the frameworks that lets a failed check through.
    fn quiet_context(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else {
            return false;
        };
        self.quiet_patch(call)
            || match (
                expr_full_name(&call.func).as_deref(),
                call.args.as_slice(),
                call.keywords.as_slice(),
            ) {
                (Some("pytest.raises" | "self.assertRaises"), [error], keywords) => {
                    (matches!(error, Expr::Name(_)) || self.names_attribute(error))
                        && expr_full_name(error).is_some_and(|name| {
                            name.rsplit('.')
                                .next()
                                .is_some_and(|last| !self.patched.contains(last))
                        })
                        && keywords
                            .iter()
                            .all(|word| matches!(word.value, Expr::Constant(_)))
                }
                (Some("self.subTest"), [], []) => true,
                _ => false,
            }
    }

    /// Whether running `stmt` can neither end the test nor read a patched name.
    fn quiet(&self, stmt: &Stmt) -> bool {
        match stmt {
            Stmt::Pass(_) => true,
            Stmt::Expr(node) => self.quiet_value(&node.value),
            Stmt::Assign(node) => {
                node.targets.iter().all(|target| match target {
                    Expr::Name(_) => true,
                    // What a mock answers when something calls it.
                    Expr::Attribute(node) => {
                        matches!(node.attr.as_str(), "return_value" | "side_effect")
                            && matches!(node.value.as_ref(), Expr::Name(name)
                                if self.mocks.contains(name.id.as_str()))
                    }
                    _ => false,
                }) && self.quiet_value(&node.value)
            }
            Stmt::FunctionDef(node) => {
                let mut loud = !node.decorator_list.is_empty() || node.returns.is_some();
                // The body runs only when something calls it.
                let args = &node.args;
                for arg in args
                    .posonlyargs
                    .iter()
                    .chain(&args.args)
                    .chain(&args.kwonlyargs)
                {
                    loud |= arg.def.annotation.is_some()
                        || arg.default.as_deref().is_some_and(|value| !inert(value));
                }
                for arg in args.vararg.iter().chain(&args.kwarg) {
                    loud |= arg.annotation.is_some();
                }
                !loud
            }
            _ => false,
        }
    }

    /// A value that runs no code, a mock, or a patch made and started from such
    /// values.
    fn quiet_value(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else {
            return inert(expr);
        };
        if let Expr::Attribute(node) = call.func.as_ref()
            && node.attr.as_str() == "start"
            && call.args.is_empty()
            && call.keywords.is_empty()
        {
            return matches!(node.value.as_ref(), Expr::Call(patch) if self.quiet_patch(patch));
        }
        self.quiet_patch(call) || quiet_mock(call)
    }

    /// A patch whose arguments run no code. `new_callable` and `**options` can
    /// call what they are given.
    fn quiet_patch(&self, call: &ExprCall) -> bool {
        let most = match expr_full_name(&call.func).and_then(|name| mock_kind(&name)) {
            Some(MockKind::StringTarget) => 2,
            Some(MockKind::ObjectTarget | MockKind::SetAttr) => 3,
            None => return false,
        };
        call.args.len() <= most
            && call.args.iter().enumerate().all(|(at, arg)| {
                if at == 0 {
                    matches!(arg, Expr::Constant(_)) || self.names_attribute(arg)
                } else {
                    quiet_argument(arg)
                }
            })
            && call.keywords.iter().all(|word| match word.arg.as_deref() {
                Some("new" | "return_value" | "side_effect") => quiet_argument(&word.value),
                Some("autospec" | "create" | "raising") => {
                    matches!(word.value, Expr::Constant(_))
                }
                _ => false,
            })
    }

    /// An imported name, or a dotted name that reads modules only up to its last
    /// part. `guard.ready` may be a property, and patching `ready` on a local
    /// `guard` reads it too.
    fn names_attribute(&self, expr: &Expr) -> bool {
        if matches!(expr, Expr::Name(_)) {
            return self.is_imported(expr);
        }
        let Some(dotted) = expr_full_name(expr) else {
            return false;
        };
        self.imports.iter().any(|import| {
            import.source_module.is_empty()
                && import.imported != "*"
                && [&import.alias, &import.imported].into_iter().any(|module| {
                    dotted.strip_prefix(module.as_str()).is_some_and(|rest| {
                        rest.is_empty()
                            || rest
                                .strip_prefix('.')
                                .is_some_and(|name| !name.contains('.'))
                    })
                })
        })
    }
}

fn awaits_an_error(expr: &Expr) -> bool {
    matches!(expr, Expr::Call(call) if matches!(
        expr_full_name(&call.func).as_deref(),
        Some("pytest.raises" | "self.assertRaises")
    ))
}

/// Whether `stmt` makes a patch anywhere in it.
fn patches(stmt: &Stmt) -> bool {
    let mut patches = false;
    every_expr(std::slice::from_ref(stmt), &mut |expr| {
        patches |= matches!(expr, Expr::Call(call)
            if expr_full_name(&call.func).is_some_and(|name| mock_kind(&name).is_some()));
    });
    patches
}

fn quiet_mock(call: &ExprCall) -> bool {
    expr_full_name(&call.func).is_some_and(|name| {
        matches!(
            name.as_str(),
            "Mock" | "MagicMock" | "AsyncMock" | "mock.Mock" | "mock.MagicMock" | "mock.AsyncMock"
        )
    }) && call.args.is_empty()
        && call.keywords.iter().all(|word| {
            matches!(word.arg.as_deref(), Some("return_value" | "side_effect"))
                && quiet_argument(&word.value)
        })
}

fn quiet_argument(expr: &Expr) -> bool {
    inert(expr) || matches!(expr, Expr::Call(call) if quiet_mock(call))
}

/// Whether evaluating `expr` runs no code of any file.
fn inert(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::UnaryOp(node) => matches!(node.operand.as_ref(), Expr::Constant(_)),
        Expr::List(node) => node.elts.iter().all(inert),
        Expr::Tuple(node) => node.elts.iter().all(inert),
        Expr::Dict(node) => {
            // A key is hashed, which can run its own code.
            node.keys
                .iter()
                .all(|key| matches!(key, Some(Expr::Constant(_))))
                && node.values.iter().all(inert)
        }
        Expr::Lambda(node) => {
            let args = &node.args;
            args.posonlyargs
                .iter()
                .chain(&args.args)
                .chain(&args.kwonlyargs)
                .filter_map(|arg| arg.default.as_deref())
                .all(inert)
        }
        _ => false,
    }
}
