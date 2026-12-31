//! A subscripted comprehension returns one element, not the list itself
//! (#19111). Lower only an unconditional, single-item identity conversion.
//! The existing evaluator still requires an assertion that passes on the
//! old result and fails on the new one.

use super::super::dunder_truthiness::plain_method;
use super::super::module_constants::mentions_identifier;
use super::{Callable, ModuleBindingFacts, PythonOwner, is_string};
use rustpython_parser::ast::{self, Expr, Stmt};

pub(super) fn read(
    source: &str,
    body: &[Stmt],
    name: &str,
    facts: &ModuleBindingFacts,
    module_owner: &PythonOwner,
) -> Option<Callable> {
    let function = body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(def) if def.name.as_str() == name => Some(def),
        _ => None,
    })?;
    let (Stmt::Return(ret), prefix) = function.body.split_last()? else {
        return None;
    };
    let (builtin, value) = projection(ret.value.as_deref()?)?;
    // No executable prelude: a nested function definition with no decorators,
    // defaults or annotations only binds its name. A competing binding of
    // the constructor anywhere in the enclosing scope invalidates the read.
    if !facts.bound_once(name)
        || !facts.unbound(builtin)
        || writes_reach_builtins(source)
        || module_owner
            .foreign_writes
            .may_rebind(builtin, &module_owner.file)
        || module_owner
            .foreign_writes
            .may_mutate_table("__builtins__", &module_owner.file)
        || body.iter().any(|stmt| match stmt {
            Stmt::FunctionDef(def) => def.name.as_str() != name && !plain_method(def),
            Stmt::Expr(doc) => !is_string(&doc.value),
            _ => true,
        })
        || prefix.iter().any(|stmt| {
            !matches!(stmt, Stmt::FunctionDef(def)
                if def.name.as_str() != builtin && plain_method(def))
        })
        || !function.decorator_list.is_empty()
        || !function.type_params.is_empty()
        || function.returns.is_some()
    {
        return None;
    }
    let args = &function.args;
    if !args.posonlyargs.is_empty()
        || !args.kwonlyargs.is_empty()
        || args.vararg.is_some()
        || args.kwarg.is_some()
        || args.args.iter().any(|arg| {
            arg.def.arg.as_str() == builtin
                || arg.def.annotation.is_some()
                || arg
                    .default
                    .as_deref()
                    .is_some_and(|expr| !matches!(expr, Expr::Constant(_)))
        })
    {
        return None;
    }
    let required = args.args.iter().filter(|arg| arg.default.is_none()).count();
    Some(Callable {
        receiver: None,
        parameters: Vec::new(),
        expression: value.clone(),
        projected_arity: Some(required..=args.args.len()),
    })
}

/// The owner's own module may replace a constructor inside a function that a
/// test calls first: `__builtins__["str"] = stable`, through an alias of that
/// mapping, or as an attribute of the `builtins` module. No code of such a
/// module is read for a harmless use.
fn writes_reach_builtins(source: &str) -> bool {
    ["__builtins__", "builtins"]
        .into_iter()
        .any(|name| mentions_identifier(source, name))
}

/// `[f("a") for f in (str,)][0]` returns `"a"`. Each constructor must
/// receive a literal already of its exact type. No filter, unselected
/// sibling, extra iteration or indirect callable may change the result.
fn projection(expr: &Expr) -> Option<(&'static str, &Expr)> {
    let Expr::Subscript(subscript) = expr else {
        return None;
    };
    let (Expr::ListComp(list), Expr::Constant(index)) =
        (subscript.value.as_ref(), subscript.slice.as_ref())
    else {
        return None;
    };
    let ([generator], Expr::Call(call)) = (list.generators.as_slice(), list.elt.as_ref()) else {
        return None;
    };
    if !matches!(&index.value, ast::Constant::Int(value) if value == &0.into())
        || generator.is_async
        || !generator.ifs.is_empty()
        || !call.keywords.is_empty()
    {
        return None;
    }
    let (Expr::Name(target), Expr::Name(callee), [argument @ Expr::Constant(literal)]) =
        (&generator.target, call.func.as_ref(), call.args.as_slice())
    else {
        return None;
    };
    let inputs = match &generator.iter {
        Expr::Tuple(tuple) => &tuple.elts,
        Expr::List(items) => &items.elts,
        _ => return None,
    };
    let [Expr::Name(factory)] = inputs.as_slice() else {
        return None;
    };
    let builtin = match &literal.value {
        ast::Constant::Str(_) => "str",
        ast::Constant::Int(_) => "int",
        ast::Constant::Bool(_) => "bool",
        _ => return None,
    };
    (target.id == callee.id && factory.id.as_str() == builtin).then_some((builtin, argument))
}
