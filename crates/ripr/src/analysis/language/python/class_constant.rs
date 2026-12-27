//! Test-class scalar constants as boundary inputs (#21909).

#[cfg(test)]
mod tests;

use super::source_facts::parse_module_result;
use super::{PythonTest, static_limits::is_simple_python_identifier};
use rustpython_parser::ast::{self, Expr, Stmt};

/// The literal of a class-constant argument at an owner call, or None.
pub(super) fn test_class_constant_value(test: &PythonTest, segment: &str) -> Option<String> {
    let (receiver, attribute) = attribute_segment(segment)?;
    if !is_simple_python_identifier(&attribute) {
        return None;
    }
    let class_name = match receiver.as_str() {
        "self" | "cls" => enclosing_test_class(test)?,
        name if is_simple_python_identifier(name) => name.to_string(),
        _ => return None,
    };
    let rebinding = &test.constant_rebinding;
    if rebinding.class_constant_instance_overridden(&class_name, &attribute)
        || test_body_overrides_self_attribute(test, &attribute)
    {
        return None;
    }
    rebinding
        .class_constants
        .iter()
        .find(|constant| constant.class_name == class_name && constant.name == attribute)
        .map(|constant| constant.value.clone())
}

fn attribute_segment(segment: &str) -> Option<(String, String)> {
    let segment = segment.trim();
    let (receiver, attribute) = segment.rsplit_once('.')?;
    if receiver.is_empty()
        || attribute.is_empty()
        || !is_bare_path(receiver)
        || !is_bare_path(attribute)
    {
        return None;
    }
    Some((receiver.to_string(), attribute.to_string()))
}

fn is_bare_path(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .next()
            .is_some_and(|first| first.is_alphabetic() || first == '_')
        && text
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

fn enclosing_test_class(test: &PythonTest) -> Option<String> {
    let (class, _) = test.qualified_name.rsplit_once('.')?;
    (!class.is_empty()).then(|| class.to_string())
}

fn test_body_overrides_self_attribute(test: &PythonTest, attribute: &str) -> bool {
    let Ok(module) = parse_module_result(&test.file, &test.body_text) else {
        return true;
    };
    let ast::Mod::Module(module) = &module else {
        return true;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return true;
    };
    body_stores_self_attribute(&function.body, attribute)
}

fn body_stores_self_attribute(body: &[Stmt], attribute: &str) -> bool {
    body.iter().any(|statement| match statement {
        Stmt::Assign(assign) => assign
            .targets
            .iter()
            .any(|target| self_attribute_name(target).as_deref() == Some(attribute)),
        Stmt::AnnAssign(assign) => {
            self_attribute_name(assign.target.as_ref()).as_deref() == Some(attribute)
        }
        Stmt::AugAssign(assign) => {
            self_attribute_name(assign.target.as_ref()).as_deref() == Some(attribute)
        }
        Stmt::If(branch) => {
            body_stores_self_attribute(&branch.body, attribute)
                || body_stores_self_attribute(&branch.orelse, attribute)
        }
        Stmt::For(looped) => body_stores_self_attribute(&looped.body, attribute),
        Stmt::AsyncFor(looped) => body_stores_self_attribute(&looped.body, attribute),
        Stmt::While(looped) => body_stores_self_attribute(&looped.body, attribute),
        Stmt::With(with) => body_stores_self_attribute(&with.body, attribute),
        Stmt::Try(try_stmt) => {
            try_stmt.handlers.iter().any(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                body_stores_self_attribute(&handler.body, attribute)
            }) || body_stores_self_attribute(&try_stmt.body, attribute)
                || body_stores_self_attribute(&try_stmt.orelse, attribute)
                || body_stores_self_attribute(&try_stmt.finalbody, attribute)
        }
        _ => false,
    })
}

fn self_attribute_name(expr: &Expr) -> Option<String> {
    let Expr::Attribute(attribute) = expr else {
        return None;
    };
    let Expr::Name(receiver) = attribute.value.as_ref() else {
        return None;
    };
    (receiver.id.as_str() == "self").then(|| attribute.attr.to_string())
}