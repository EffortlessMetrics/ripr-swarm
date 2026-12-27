//! Which assertion of a test observes a call at the changed boundary, when it
//! is not the one the sink alignment credited (#22157).
//!
//! The alignment gates read one assertion per test, so any other assertion
//! has to show on its own that it compares what the owner returned.

use super::super::approx_band::parse_expression;
use super::super::related_tests::{
    import_source_module_matches_owner, owner_class_locals, owner_method_called_locals,
    owner_module_callees, test_rebinds_import_alias,
};
use super::super::source_facts::parse_module_result;
use super::super::{PythonOwner, PythonTest};
use super::selection_literal;
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, CmpOp, Expr, Mod, Stmt};

fn statement(text: &str) -> Option<Stmt> {
    let Mod::Module(module) =
        parse_module_result(std::path::Path::new("t.py"), &format!("{}\n", text.trim())).ok()?
    else {
        return None;
    };
    let mut body = module.body.into_iter();
    body.next().filter(|_| body.next().is_none())
}

/// The ways `test` spells a call of the owner itself, arguments left out:
/// `f`, `mod.f`, `Cart().total`, `cart.total`. A method of the same name on
/// another object is not one.
pub(super) fn owner_calls(test: &PythonTest, owner: &PythonOwner) -> Vec<String> {
    let method = &owner.name;
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        let mut calls = owner_module_callees(test, owner);
        // The bare name is the owner's in its own file, or when every star
        // import reads the owner's module and nothing else imports the name.
        let mut stars = test
            .imports
            .iter()
            .filter(|import| import.imported == "*")
            .peekable();
        let starred = stars.peek().is_some()
            && stars.all(|import| import_source_module_matches_owner(import, owner, &test.file));
        if (test.file == owner.file || starred)
            && !test.imports.iter().any(|import| import.alias == *method)
            && !test_rebinds_import_alias(test, method)
        {
            calls.push(method.clone());
        }
        return calls;
    }
    let Some((class, _)) = owner.qualified_name.rsplit_once('.') else {
        return Vec::new();
    };
    let classes = owner_class_locals(test, owner, class);
    owner_method_called_locals(test, owner, class, method)
        .into_iter()
        .chain(classes.iter().map(|class| format!("{class}()")))
        .chain(classes.iter().cloned())
        .map(|receiver| format!("{receiver}.{method}"))
        .collect()
}

fn spelling(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => Some(format!(
            "{}.{}",
            spelling(&attribute.value)?,
            attribute.attr
        )),
        Expr::Call(call) => Some(format!("{}()", spelling(&call.func)?)),
        _ => None,
    }
}

/// Whether `expr` is a call spelled like one of `names`.
fn calls(expr: &Expr, names: &[String]) -> bool {
    matches!(expr, Expr::Call(call)
        if spelling(&call.func).is_some_and(|name| names.contains(&name)))
}

/// Whether evaluating `expr` runs no code that could raise: names, literals
/// and displays of them.
fn runs_nothing(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::UnaryOp(_) => selection_literal(expr),
        Expr::List(items) => items.elts.iter().all(runs_nothing),
        Expr::Tuple(items) => items.elts.iter().all(runs_nothing),
        Expr::Dict(items) => {
            items
                .keys
                .iter()
                .all(|key| matches!(key, Some(Expr::Constant(_))))
                && items.values.iter().all(runs_nothing)
        }
        _ => false,
    }
}

/// Whether `text` is one statement that only makes the call, with arguments
/// that cannot raise before the owner runs (`total(3, fail())` can).
pub(super) fn only_calls(text: &str, names: &[String]) -> bool {
    fn plain_arguments(expr: &Expr) -> bool {
        match expr {
            Expr::Call(call) => {
                plain_arguments(&call.func)
                    && call.args.iter().all(runs_nothing)
                    && call
                        .keywords
                        .iter()
                        .all(|keyword| keyword.arg.is_some() && runs_nothing(&keyword.value))
            }
            Expr::Attribute(attribute) => plain_arguments(&attribute.value),
            _ => true,
        }
    }
    matches!(statement(text), Some(Stmt::Expr(expr))
        if calls(&expr.value, names) && plain_arguments(&expr.value))
}

/// Whether the assertion compares the whole result of the call with a literal
/// (`assert f(3) == 6`, `self.assertEqual(f(3), 6)`), directly or through
/// `local`, a name that `source` binds to the call.
pub(super) fn compares_result(
    assertion: &str,
    names: &[String],
    local: Option<(&str, &str)>,
) -> bool {
    let result = |expr: &Expr| match local {
        None => calls(expr, names),
        Some((local, source)) => {
            matches!(expr, Expr::Name(name) if name.id.as_str() == local)
                && parse_expression(source).is_some_and(|value| calls(&value, names))
        }
    };
    let pair = |left: &Expr, right: &Expr| {
        (result(left) && selection_literal(right)) || (selection_literal(left) && result(right))
    };
    match statement(assertion) {
        Some(Stmt::Assert(ast::StmtAssert { test, .. })) => {
            matches!(test.as_ref(), Expr::Compare(compare)
                if matches!(compare.ops.as_slice(), [CmpOp::Eq | CmpOp::Is])
                    && compare.comparators.iter().all(|right| pair(&compare.left, right)))
        }
        Some(Stmt::Expr(expr)) => {
            matches!(expr.value.as_ref(), Expr::Call(call)
                if matches!(call.func.as_ref(), Expr::Attribute(method)
                    if matches!(method.attr.as_str(), "assertEqual" | "assertIs"))
                    && matches!(call.args.as_slice(), [left, right, ..] if pair(left, right)))
        }
        _ => false,
    }
}
