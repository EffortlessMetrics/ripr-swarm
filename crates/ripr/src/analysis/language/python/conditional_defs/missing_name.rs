//! Which tests would fail if a conditional definition did not exist (#20409).
//!
//! ```python
//! if sys.platform == "win32":
//!     def f(x): ...
//!
//! def test_f():
//!     if hasattr(app, "f"):
//!         assert app.f(3) == 6
//! ```
//!
//! Where the block does not run, `f` is not defined, and this test passes with
//! any body of `f`. A test written for such a name often allows for that, so
//! an exact assertion on `f(3)` is no evidence by itself.
//!
//! A test counts here only when it reads the name on a path with no way
//! around: every statement of the test is an assignment, expression, assertion
//! or import, or a `with` whose only context expects one built-in exception
//! that a missing name does not raise. The list is closed: an `if`, a `try`, a
//! loop, a `return`, another context manager, a skip call or an unparsed body
//! all refuse the test. A skip outside the body is read in `outside_skip.rs`.

use super::super::exception_variant::builtin_exception_parent;
use super::super::module_constants::walk_expr;
use super::super::source_facts::parse_module_result;
use super::super::{PythonTest, call_failure, expr_full_name};
use rustpython_parser::ast::{self, Expr, Stmt};

/// Whether `test` fails when its module under test does not define `name`.
pub(super) fn fails_without(test: &PythonTest, name: &str) -> bool {
    // Python supplies a built-in in the place of a missing definition.
    if call_failure::builtin(name) || !test.body_text.contains(name) {
        return false;
    }
    let Ok(ast::Mod::Module(module)) = parse_module_result(&test.file, &test.body_text) else {
        return false;
    };
    let [statement] = module.body.as_slice() else {
        return false;
    };
    let (arguments, body) = match statement {
        Stmt::FunctionDef(function) => (&function.args, &function.body),
        Stmt::AsyncFunctionDef(function) => (&function.args, &function.body),
        _ => return false,
    };
    // A parameter or a local of the same name is not the definition.
    let mut own: Vec<String> = arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .map(|argument| argument.def.arg.to_string())
        .collect();
    if !straight_line(body, &mut own) {
        return false;
    }
    let locals: Vec<&str> = test
        .imports
        .iter()
        .filter_map(|import| match import.imported.as_str() {
            imported if imported == name => Some(import.alias.as_str()),
            "*" => Some(name),
            _ => None,
        })
        .filter(|local| !own.iter().any(|bound| bound == local))
        .collect();
    reads_in(body, &Reading { name, locals })
}

/// Whether nothing in `body` can leave a statement out; collects the names it
/// binds.
fn straight_line(body: &[Stmt], bound: &mut Vec<String>) -> bool {
    body.iter().all(|stmt| match stmt {
        Stmt::Assign(assign) => {
            assign.targets.iter().for_each(|target| bind(target, bound));
            !may_skip(&assign.value)
        }
        Stmt::AnnAssign(assign) => {
            bind(&assign.target, bound);
            assign.value.as_deref().is_none_or(|value| !may_skip(value))
        }
        Stmt::AugAssign(assign) => {
            bind(&assign.target, bound);
            !may_skip(&assign.value)
        }
        Stmt::Expr(expression) => !may_skip(&expression.value),
        Stmt::Assert(assertion) => !may_skip(&assertion.test),
        Stmt::Import(_) | Stmt::ImportFrom(_) | Stmt::Pass(_) => true,
        Stmt::With(with) => {
            matches!(with.items.as_slice(), [item] if expects_another_error(&item.context_expr))
                && straight_line(&with.body, bound)
        }
        _ => false,
    })
}

fn bind(target: &Expr, bound: &mut Vec<String>) {
    walk_expr(target, &mut |inner| {
        if let Expr::Name(name) = inner {
            bound.push(name.id.to_string());
        }
    });
}

/// `pytest.raises(ValueError)` and `self.assertRaises(ValueError)`: a missing
/// name raises `NameError`, `AttributeError` or `ImportError`, which leaves
/// the block as a failure.
fn expects_another_error(context: &Expr) -> bool {
    let Expr::Call(call) = context else {
        return false;
    };
    let expects = expr_full_name(&call.func).is_some_and(|name| {
        matches!(
            name.rsplit('.').next(),
            Some("raises" | "assertRaises" | "assertRaisesRegex")
        )
    });
    let Some(Expr::Name(error)) = call.args.first() else {
        return false;
    };
    expects
        && builtin_exception_parent(&error.id).is_some()
        && !matches!(
            error.id.as_str(),
            "BaseException"
                | "Exception"
                | "NameError"
                | "UnboundLocalError"
                | "AttributeError"
                | "ImportError"
                | "ModuleNotFoundError"
        )
}

/// Whether `expression` calls something that ends the test without a failure,
/// or binds a name in a place [`bind`] does not read.
fn may_skip(expression: &Expr) -> bool {
    let mut found = false;
    walk_expr(expression, &mut |inner| match inner {
        Expr::NamedExpr(_) => found = true,
        Expr::Call(call) => {
            found |= expr_full_name(&call.func).is_some_and(|name| {
                let last = name.rsplit('.').next().unwrap_or_default().to_lowercase();
                ["skip", "xfail", "require", "exit"]
                    .iter()
                    .any(|word| last.contains(word))
            });
        }
        _ => {}
    });
    found
}

/// The definition's name, and the bare names the test file imports it as.
struct Reading<'a> {
    name: &'a str,
    locals: Vec<&'a str>,
}

fn reads_in(body: &[Stmt], reading: &Reading<'_>) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::Assign(assign) => reading.always_reads(&assign.value),
        Stmt::AnnAssign(assign) => assign
            .value
            .as_deref()
            .is_some_and(|value| reading.always_reads(value)),
        Stmt::AugAssign(assign) => reading.always_reads(&assign.value),
        Stmt::Expr(expression) => reading.always_reads(&expression.value),
        Stmt::Assert(assertion) => reading.always_reads(&assertion.test),
        Stmt::ImportFrom(import) => import
            .names
            .iter()
            .any(|alias| alias.name.as_str() == reading.name),
        Stmt::With(with) => reads_in(&with.body, reading),
        _ => false,
    })
}

impl Reading<'_> {
    /// Whether evaluating `expression` always evaluates the name. A part that
    /// may be left out (`a and b`, `x if c else y`, a lambda or comprehension
    /// body) is not read.
    fn always_reads(&self, expression: &Expr) -> bool {
        let reads = |inner: &Expr| self.always_reads(inner);
        match expression {
            Expr::Name(name) => self.locals.contains(&name.id.as_str()),
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == self.name || reads(&attribute.value)
            }
            Expr::Call(call) => {
                reads(&call.func)
                    || call.args.iter().any(reads)
                    || call.keywords.iter().any(|keyword| reads(&keyword.value))
            }
            Expr::Compare(compare) => {
                reads(&compare.left) || compare.comparators.first().is_some_and(reads)
            }
            Expr::BoolOp(either) => either.values.first().is_some_and(reads),
            Expr::IfExp(choice) => reads(&choice.test),
            Expr::BinOp(binary) => reads(&binary.left) || reads(&binary.right),
            Expr::UnaryOp(unary) => reads(&unary.operand),
            Expr::Await(awaited) => reads(&awaited.value),
            Expr::Starred(starred) => reads(&starred.value),
            Expr::Subscript(item) => reads(&item.value) || reads(&item.slice),
            Expr::Tuple(tuple) => tuple.elts.iter().any(reads),
            Expr::List(list) => list.elts.iter().any(reads),
            Expr::Set(set) => set.elts.iter().any(reads),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
