//! A field that nothing reads (#23094).
//!
//! ```python
//! class ClickException(Exception):
//!     def __init__(self, message):
//!         self.show_color = resolve_color_default()
//!         self.message = message
//!
//!     def format_message(self):
//!         return self.message
//! ```
//!
//! `resolve_color_default` reads an object of the running program, but its
//! result is no part of what `format_message` returns. The call takes nothing it
//! could change, and no code of a library reads the field: `string.Template`
//! reads `self.template`.

use super::{defined, methods_named};
use rustpython_parser::ast::{self, Expr, ExprContext, Stmt};
use std::collections::BTreeSet;

/// Builtin bases that read no field an `__init__` may set.
const PLAIN_BASES: [&str; 13] = [
    "ArithmeticError",
    "AssertionError",
    "BaseException",
    "Exception",
    "IndexError",
    "KeyError",
    "LookupError",
    "NotImplementedError",
    "RuntimeError",
    "RuntimeWarning",
    "TypeError",
    "ValueError",
    "object",
];

/// Whether the text of the file shows all code that may read a field of an
/// object: every base is one of `chain` or a plain builtin, which `bound` says
/// the file does not rebind.
pub(super) fn all_readers_show(chain: &[&ast::StmtClassDef], bound: impl Fn(&str) -> bool) -> bool {
    !chain.is_empty()
        && chain.iter().all(|class| {
            class.decorator_list.is_empty()
                && class.keywords.is_empty()
                && class.bases.iter().all(|base| {
                    let Expr::Name(base) = base else {
                        return false;
                    };
                    let base = base.id.as_str();
                    chain.iter().any(|class| class.name.as_str() == base)
                        || PLAIN_BASES.contains(&base) && !bound(base)
                })
        })
}

/// `show_color` of `self.show_color = resolve_color_default()`, where no class
/// of the chain handles the write and the function is none of `locals`.
pub(super) fn stored_field<'s>(
    statement: &'s Stmt,
    chain: &[&ast::StmtClassDef],
    locals: &BTreeSet<String>,
) -> Option<&'s str> {
    let (target, value) = match statement {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, assign.value.as_ref()),
            _ => return None,
        },
        Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
        _ => return None,
    };
    let (Expr::Attribute(field), Expr::Call(call)) = (target, value) else {
        return None;
    };
    let Expr::Name(function) = call.func.as_ref() else {
        return None;
    };
    let mut given = call
        .args
        .iter()
        .chain(call.keywords.iter().map(|keyword| &keyword.value));
    if !is_self(&field.value)
        || locals.contains(function.id.as_str())
        || !given.all(|value| matches!(value, Expr::Constant(_)))
    {
        return None;
    }
    let field = field.attr.as_str();
    let handled = chain.iter().any(|class| {
        !methods_named(class, "__setattr__").is_empty()
            || class
                .body
                .iter()
                .any(|part| defined(part).iter().any(|name| name == field))
    });
    (!handled).then_some(field)
}

/// The names a function binds: parameters, assignments, imports.
pub(super) fn locals_of(function: &ast::StmtFunctionDef) -> BTreeSet<String> {
    let given = &function.args;
    let mut found: BTreeSet<String> = given
        .posonlyargs
        .iter()
        .chain(&given.args)
        .chain(&given.kwonlyargs)
        .map(|parameter| parameter.def.arg.to_string())
        .chain(
            given
                .vararg
                .iter()
                .chain(&given.kwarg)
                .map(|rest| rest.arg.to_string()),
        )
        .collect();
    found.extend(function.body.iter().flat_map(defined));
    found
}

pub(super) fn is_loaded(name: &ast::ExprName) -> bool {
    !matches!(name.ctx, ExprContext::Store)
}

/// The fields that code reads by name.
#[derive(Default)]
pub(super) struct FieldReads {
    names: BTreeSet<String>,
    /// `self` handed on whole is one more than its fields read.
    whole: usize,
    fields: usize,
}

impl FieldReads {
    pub(super) fn note(&mut self, expr: &Expr) {
        match expr {
            Expr::Attribute(attribute) => {
                self.names.insert(attribute.attr.to_string());
                self.fields += usize::from(is_self(&attribute.value));
            }
            expr => self.whole += usize::from(is_self(expr)),
        }
    }

    /// `show(self)`, `vars(self)` or `self.__dict__` may read any field.
    pub(super) fn hold(&self, field: &str) -> bool {
        self.whole > self.fields || self.names.contains("__dict__") || self.names.contains(field)
    }
}

fn is_self(expr: &Expr) -> bool {
    matches!(expr, Expr::Name(name) if name.id.as_str() == "self")
}
