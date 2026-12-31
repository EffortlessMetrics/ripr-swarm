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
//! result is no part of what `format_message` returns.

use super::super::super::module_constants::walk_expr;
use super::{defined, methods_named};
use rustpython_parser::ast::{self, Expr, Stmt};
use std::collections::BTreeSet;

/// `show_color` of `self.show_color = resolve_color_default()`, where the
/// statement does nothing else and no class of the chain handles the write.
pub(super) fn stored_field<'s>(
    statement: &'s Stmt,
    chain: &[&ast::StmtClassDef],
) -> Option<&'s str> {
    let (target, value) = match statement {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, assign.value.as_ref()),
            _ => return None,
        },
        Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
        _ => return None,
    };
    let Expr::Attribute(field) = target else {
        return None;
    };
    if !is_self(&field.value) {
        return None;
    }
    if chain.is_empty() {
        return None;
    }
    let mut binds = false;
    walk_expr(value, &mut |inner| {
        binds |= matches!(inner, Expr::NamedExpr(_));
    });
    let field = field.attr.as_str();
    let handled = chain.iter().any(|class| {
        !methods_named(class, "__setattr__").is_empty()
            || class
                .body
                .iter()
                .any(|part| defined(part).iter().any(|name| name == field))
    });
    (!binds && !handled).then_some(field)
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
