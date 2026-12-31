//! A test that reads only that a mock was called, not with what (#23232).
//!
//! `client.send(n, timeout=5)` made `client.send(n, timeout=10)` changes one
//! argument. With `c = Mock()`, `c.send.assert_called_once()`, `c.send.called`
//! and `c.send.call_count` answer both versions alike.
//!
//! Every use of the mock in the test must be its one binding to a call of
//! `Mock`, `MagicMock` or `AsyncMock` without arguments, an argument of a call
//! of the owner, such a read, or a `return_value` set on one of its methods.
//! Any other use (`call_args`, `side_effect`, a helper it is handed to) may
//! read the argument.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::sink_alignment::parse_test_function_scope;
use super::super::{PythonOwner, PythonTest, expr_full_name};
use super::owner_call_names_by_class;
use rustpython_parser::ast::{Expr, ExprContext, Stmt};

/// Whether `test` reads no argument of the calls the owner makes on `local`.
pub(super) fn reads_only_calls(test: &PythonTest, owner: &PythonOwner, local: &str) -> bool {
    let Some((parameters, body)) = parse_test_function_scope(&test.body_text) else {
        return false;
    };
    if parameters.iter().any(|parameter| parameter == local) {
        return false;
    }
    let is_it = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == local);
    let mut built = 0_usize;
    visit_statements(&body, &mut |statement| {
        if let Stmt::Assign(assign) = statement
            && let [target] = assign.targets.as_slice()
            && is_it(target)
            && is_plain_mock(test, &assign.value)
        {
            built += 1;
        }
    });
    let callees = owner_call_names_by_class(test, owner);
    let mut uses = 0_usize;
    let mut understood = built;
    visit_exprs_in_statements(&body, &mut |expr| {
        uses += usize::from(is_it(expr));
        understood += match expr {
            Expr::Call(call)
                if expr_full_name(&call.func).is_some_and(|name| callees.contains(&name)) =>
            {
                call.args.iter().filter(|value| is_it(value)).count()
                    + call
                        .keywords
                        .iter()
                        .filter(|keyword| is_it(&keyword.value))
                        .count()
            }
            Expr::Call(call) if call.args.is_empty() && call.keywords.is_empty() => {
                usize::from(is_read(
                    &call.func,
                    &["assert_called", "assert_called_once", "assert_not_called"],
                    &is_it,
                ))
            }
            Expr::Attribute(attribute) if matches!(attribute.ctx, ExprContext::Load) => {
                usize::from(is_read(expr, &["called", "call_count"], &is_it))
            }
            Expr::Attribute(attribute) if matches!(attribute.ctx, ExprContext::Store) => {
                usize::from(is_read(expr, &["return_value"], &is_it))
            }
            _ => 0,
        };
    });
    built == 1 && uses == understood
}

/// `local.<read>` or `local.<method>.<read>`.
fn is_read(expr: &Expr, reads: &[&str], is_it: &impl Fn(&Expr) -> bool) -> bool {
    let Expr::Attribute(attribute) = expr else {
        return false;
    };
    reads.contains(&attribute.attr.as_str())
        && match attribute.value.as_ref() {
            Expr::Attribute(method) => is_it(&method.value),
            object => is_it(object),
        }
}

/// `Mock()`, `MagicMock()` or `AsyncMock()` of `unittest.mock`, without a
/// `side_effect`, `spec` or other argument.
fn is_plain_mock(test: &PythonTest, value: &Expr) -> bool {
    let Expr::Call(call) = value else {
        return false;
    };
    call.args.is_empty() && call.keywords.is_empty() && mock_class(test, &call.func).is_some()
}

/// The class `callee` names when that is one of the three mock classes of
/// `unittest.mock`.
pub(in crate::analysis::language::python) fn mock_class(
    test: &PythonTest,
    callee: &Expr,
) -> Option<String> {
    let callee = expr_full_name(callee)?;
    let (module, class) = callee.rsplit_once('.').unwrap_or(("", &callee));
    if !matches!(class, "Mock" | "MagicMock" | "AsyncMock") {
        return None;
    }
    let first = callee.split('.').next().unwrap_or(&callee);
    let mut bound = test.imports.iter().filter(|import| {
        import.alias == first || import.alias.is_empty() && import.imported == first
    });
    let (Some(import), None) = (bound.next(), bound.next()) else {
        return None;
    };
    let is_mock = !test.constant_rebinding.module_rebinds(first)
        && match module {
            "" => {
                import.imported == class
                    && matches!(import.source_module.as_str(), "unittest.mock" | "mock")
            }
            "mock" => {
                import.imported == "mock"
                    && matches!(import.source_module.as_str(), "unittest" | "")
            }
            _ => false,
        };
    is_mock.then(|| class.to_string())
}
