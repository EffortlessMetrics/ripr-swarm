//! Test-class scalar constants as boundary inputs (#21909).

#[cfg(test)]
mod tests;

use super::module_constants::class_attribute_stores;
use super::source_facts::parse_module_result;
use super::{PythonTest, static_limits::is_simple_python_identifier};
use rustpython_parser::ast::{self, Stmt};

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
        || test_body_overrides_class_attribute(test, &class_name, &attribute)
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

fn test_body_overrides_class_attribute(
    test: &PythonTest,
    class_name: &str,
    attribute: &str,
) -> bool {
    let Ok(module) = parse_module_result(&test.file, &test.body_text) else {
        return true;
    };
    let ast::Mod::Module(module) = &module else {
        return true;
    };
    let Some(body) = single_test_function_body(&module.body) else {
        return true;
    };
    class_attribute_stores(body, class_name)
        .into_iter()
        .any(|(_, attr)| attr == attribute || attr == "*")
}

fn single_test_function_body(statements: &[Stmt]) -> Option<&[Stmt]> {
    match statements {
        [Stmt::FunctionDef(function)] => Some(&function.body),
        [Stmt::AsyncFunctionDef(function)] => Some(&function.body),
        _ => None,
    }
}
