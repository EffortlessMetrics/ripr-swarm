//! Check indirect stores before trusting the inline constructor argument.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::source_facts::parse_module_result;
use super::PythonOwner;
use rustpython_parser::ast::{Constant, Expr, ExprCall, ExprContext, Mod, Stmt};

/// Like the direct-write check, consider the entire class. Its constructor
/// or the observed method can call a helper that changes the attribute.
pub(super) fn may_replace(source: &str, owner: &PythonOwner, attr: &str) -> bool {
    // Avoid a second parse for ordinary classes that use only direct access.
    if source.is_ascii()
        && !["setattr", "delattr", "__dict__", "vars"]
            .iter()
            .any(|name| source.contains(name))
    {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return true;
    };
    let Some(class) = module.body.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == owner.class_path => Some(class),
        _ => None,
    }) else {
        return true;
    };
    let mut writes = false;
    visit_statements(&class.body, &mut |stmt| {
        // Once a namespace escapes to an alias, a later store need not
        // mention the receiver at all.
        writes |= match stmt {
            Stmt::Assign(a) => namespace(&a.value),
            Stmt::AnnAssign(a) => a.value.as_deref().is_some_and(namespace),
            _ => false,
        };
    });
    visit_exprs_in_statements(&class.body, &mut |expr| {
        writes |= match expr {
            Expr::Attribute(a) => a.attr.as_str() == "__dict__" && a.ctx != ExprContext::Load,
            Expr::Subscript(s) => {
                s.ctx != ExprContext::Load && namespace(&s.value) && possible_key(&s.slice, attr)
            }
            Expr::NamedExpr(a) => namespace(&a.value),
            Expr::Call(call) => call_writes(call, attr),
            _ => false,
        };
    });
    writes
}

fn namespace(expr: &Expr) -> bool {
    match expr {
        Expr::Attribute(a) => a.attr.as_str() == "__dict__",
        Expr::Call(call) => matches!(callee(&call.func), Some("vars")) && !call.args.is_empty(),
        _ => false,
    }
}

fn callee(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(n) => Some(n.id.as_str()),
        Expr::Attribute(a) => Some(a.attr.as_str()),
        _ => None,
    }
}

fn possible_key(key: &Expr, attr: &str) -> bool {
    !matches!(key, Expr::Constant(c) if matches!(&c.value, Constant::Str(k) if k != attr))
}

fn call_writes(call: &ExprCall, attr: &str) -> bool {
    let Some(name) = callee(&call.func) else {
        return false;
    };
    if matches!(name, "setattr" | "delattr" | "__setattr__" | "__delattr__") {
        let trailing_value = usize::from(matches!(name, "setattr" | "__setattr__"));
        return !call.keywords.is_empty()
            || call.args.iter().any(|arg| matches!(arg, Expr::Starred(_)))
            || call
                .args
                .iter()
                .rev()
                .nth(trailing_value)
                .is_none_or(|key| possible_key(key, attr) || possible_key(key, "__dict__"));
    }
    let Expr::Attribute(method) = call.func.as_ref() else {
        return false;
    };
    let (name, args) = if namespace(&method.value) {
        (name, call.args.as_slice())
    } else if let Some((receiver, rest)) = call.args.split_first()
        && namespace(receiver)
    {
        // Both dict methods and operator functions can take the instance
        // dictionary as their first argument. Reuse the same key checks.
        let method_name = match (callee(&method.value), name) {
            (Some("dict"), method) => method,
            (Some("operator"), "setitem" | "__setitem__") => "__setitem__",
            (Some("operator"), "delitem" | "__delitem__") => "__delitem__",
            (Some("operator"), "ior" | "__ior__") => "__ior__",
            _ => return false,
        };
        (method_name, rest)
    } else {
        return false;
    };
    match name {
        "get" | "keys" | "values" | "items" | "copy" | "__getitem__" | "__contains__" => false,
        "pop" | "setdefault" | "__setitem__" | "__delitem__" => {
            args.first().is_none_or(|key| possible_key(key, attr))
        }
        "update" | "__ior__" => {
            call.keywords
                .iter()
                .any(|kw| kw.arg.as_ref().is_none_or(|k| k.as_str() == attr))
                || args.iter().any(|arg| match arg {
                    Expr::Dict(dict) => dict
                        .keys
                        .iter()
                        .any(|key| key.as_ref().is_none_or(|key| possible_key(key, attr))),
                    _ => true,
                })
        }
        _ => true,
    }
}
