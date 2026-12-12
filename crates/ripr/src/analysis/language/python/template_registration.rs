//! Django template-library registration decorators (#18099).
//!
//! `@register.filter`, `@register.simple_tag`, `@register.simple_block_tag`,
//! `@register.inclusion_tag(...)` and `@register.tag` store the function in
//! the library's table and return the same function object, in their bare and
//! call forms alike (`django/template/library.py`), except bare
//! `@register.inclusion_tag`, whose first parameter is the template name. A test that calls
//! `filters.dayssince(...)` therefore runs the decorated body unchanged, so the
//! decorator does not stand between the test and the owner.
//!
//! The recognizer reads only the owner's own file and fails closed: the
//! receiver must be a module-level name bound exactly once to
//! `template.Library()` (with `from django import template`) or `Library()`
//! (with `from django.template import Library`), nothing may assign a
//! same-named attribute, and the owner must be a module-level function. Any
//! other decorator, including Django wrappers such as `stringfilter`, keeps
//! the `decorator_indirection` limit.

use super::PythonOwner;
use super::module_constants::ModuleBindingFacts;
use super::source_facts::parse_module_result;
use super::static_limits::is_simple_python_identifier;
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::path::Path;

/// Library methods that return the decorated function itself.
const IDENTITY_METHODS: [&str; 5] = [
    "filter",
    "simple_tag",
    "simple_block_tag",
    "inclusion_tag",
    "tag",
];

/// Whether `decorator` (`register.filter`, call arguments already dropped) is a
/// Django template-library registration on a receiver bound in `owner_source`
/// to a `django.template.Library` instance.
pub(super) fn is_template_registration_decorator(
    decorator: &str,
    owner: &PythonOwner,
    owner_source: &str,
) -> bool {
    let Some((receiver, method)) = decorator.split_once('.') else {
        return false;
    };
    if owner_source.is_empty()
        || !owner.class_path.is_empty()
        || !is_simple_python_identifier(receiver)
        || !IDENTITY_METHODS.contains(&method)
    {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<owner>"), owner_source) else {
        return false;
    };
    let facts = ModuleBindingFacts::of(owner_source, &module.body);
    if !facts.bound_once(receiver)
        || facts.may_assign_attribute(method)
        || !facts.bound_once(&owner.name)
        || !owner_decorated_in_returning_form(&module.body, &owner.name, receiver, method)
    {
        return false;
    }
    module.body.iter().any(|stmt| {
        let Stmt::Assign(assign) = stmt else {
            return false;
        };
        matches!(
            assign.targets.as_slice(),
            [Expr::Name(target)] if target.id.as_str() == receiver
        ) && constructs_library(&assign.value, &module.body, &facts)
    })
}

/// Whether the owner's own `def` carries `@<receiver>.<method>` in a form
/// that returns the function. `inclusion_tag` takes the template name first,
/// so only its call form (`@register.inclusion_tag("x.html")`) returns the
/// function; bare `@register.inclusion_tag` passes the function as the file
/// name and binds the owner's name to Django's inner decorator, which never
/// runs the body. The other methods return the function in both forms. A
/// call form counts only when every argument is a literal: Django's methods
/// also accept the function itself (`register.filter(fn)`), and then return
/// that function, which wraps the owner (review of #18590).
fn owner_decorated_in_returning_form(
    body: &[Stmt],
    owner: &str,
    receiver: &str,
    method: &str,
) -> bool {
    let decorators = body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner => {
            Some(&function.decorator_list)
        }
        _ => None,
    });
    decorators.is_some_and(|decorators| {
        decorators.iter().any(|decorator| {
            let (target, called) = match decorator {
                Expr::Call(call) => {
                    // A callable argument changes what the call returns:
                    // `@register.filter(replace)` registers and returns
                    // `replace`, which then wraps the owner. Only literal
                    // arguments (names, flags) leave the owner returned.
                    let literal = |value: &Expr| matches!(value, Expr::Constant(_));
                    if !call.args.iter().all(literal)
                        || !call
                            .keywords
                            .iter()
                            .all(|keyword| keyword.arg.is_some() && literal(&keyword.value))
                    {
                        return false;
                    }
                    (call.func.as_ref(), true)
                }
                other => (other, false),
            };
            let named = matches!(target, Expr::Attribute(attribute)
                if attribute.attr.as_str() == method
                    && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == receiver));
            named && (called || method != "inclusion_tag")
        })
    })
}

/// `template.Library()` with `template` bound once by `from django import
/// template`, or `Library()` with `Library` bound once by `from
/// django.template import Library`. Any argument is refused: the real
/// constructor takes none.
fn constructs_library(value: &Expr, body: &[Stmt], facts: &ModuleBindingFacts) -> bool {
    let Expr::Call(call) = value else {
        return false;
    };
    if !call.args.is_empty() || !call.keywords.is_empty() {
        return false;
    }
    match call.func.as_ref() {
        Expr::Attribute(attribute) if attribute.attr.as_str() == "Library" => {
            matches!(attribute.value.as_ref(), Expr::Name(name)
                if name.id.as_str() == "template"
                    && facts.bound_once("template")
                    && !facts.may_assign_attribute("Library")
                    && imports_from(body, "django", "template"))
        }
        Expr::Name(name) if name.id.as_str() == "Library" => {
            facts.bound_once("Library") && imports_from(body, "django.template", "Library")
        }
        _ => false,
    }
}

/// Whether the module has a top-level `from <module> import <name>` with no
/// alias.
fn imports_from(body: &[Stmt], module: &str, name: &str) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::ImportFrom(import) => {
            import.level.is_none_or(|level| level.to_u32() == 0)
                && import.module.as_deref() == Some(module)
                && import
                    .names
                    .iter()
                    .any(|alias| alias.name.as_str() == name && alias.asname.is_none())
        }
        _ => false,
    })
}

#[cfg(test)]
mod tests;
