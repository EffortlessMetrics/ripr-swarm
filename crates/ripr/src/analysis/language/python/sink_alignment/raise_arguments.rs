//! An edit confined to the arguments of a `raise` that keeps its class
//! (#20640).
//!
//! `raise TypeError("bad %s" % type(v))` to `raise TypeError("bad %s" %
//! repr(v))` changes what the exception carries. Whether the raise fires and
//! which class it raises are as they were, so an error assertion that spells
//! the class (`pytest.raises(TypeError)`) or passes a value named like an
//! owner parameter passes for the old and the new line alike. The
//! changed-sink-token fallback, which reads every token of a control-flow
//! line whose edit changed no identifier, therefore credits nothing for such
//! an edit. The owner-call branches still credit a test whose own call
//! reaches the raise.

use super::super::source_facts::parse_module_result;
use rustpython_parser::ast::{Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Whether `old` and `new` are both a one-line `raise Cls` / `raise Cls(...)`
/// of the same plain or dotted class expression with the same cause, and so
/// differ only in the constructor's arguments. Any other statement, a class
/// expression that differs, a cause that differs or a line that does not
/// parse is not such an edit.
pub(in super::super) fn same_class_raise_argument_edit(old: &str, new: &str) -> bool {
    let (old, new) = (old.trim(), new.trim());
    if old == new {
        return false;
    }
    match (raise_shape(old), raise_shape(new)) {
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}

/// The source text of the raised class expression and of the cause.
fn raise_shape(line: &str) -> Option<(String, Option<String>)> {
    let Mod::Module(module) = parse_module_result(Path::new("raise.py"), line).ok()? else {
        return None;
    };
    let [Stmt::Raise(raise)] = module.body.as_slice() else {
        return None;
    };
    let text = |expr: &Expr| {
        line.get(usize::from(expr.range().start())..usize::from(expr.range().end()))
            .map(str::to_string)
    };
    let class = match raise.exc.as_deref()? {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    if !matches!(class, Expr::Name(_) | Expr::Attribute(_)) {
        return None;
    }
    let cause = match raise.cause.as_deref() {
        Some(cause) => Some(text(cause)?),
        None => None,
    };
    Some((text(class)?, cause))
}

#[cfg(test)]
mod tests;
