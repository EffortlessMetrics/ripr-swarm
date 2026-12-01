//! Positive CommonJS class aliases for direct Jest boundary observations (#16493).
//! Only inspect files for a complete, present export and a unique plain binding.
//! The checks use this run's source even when extraction came from disk.

use super::bounded_read::read_config_capped;
use super::commonjs_reexports::plain_class_export;
use super::parse::parse_on_worker;
use super::related_tests::package_root_for_file_path;
use oxc_ast::ast::{
    Argument, CallExpression, ClassElement, Expression, MethodDefinitionKind, Statement,
};
use std::path::Path;

// Node's package reader rejects a present non-string name or type. Only
// these fields affect loading the direct .js file in this relation.
#[derive(serde::Deserialize)]
struct PackageScope {
    #[serde(default, rename = "name")]
    _name: String,
    #[serde(default = "commonjs_type", rename = "type")]
    kind: String,
}

fn commonjs_type() -> String {
    "commonjs".to_owned()
}

pub(super) fn runtime_file(file: &Path, root: &Path) -> bool {
    match file.extension().and_then(|ext| ext.to_str()) {
        Some("cjs") => true,
        Some("js") => package_root_for_file_path(file, root)
            .and_then(|package| read_config_capped(&root.join(package).join("package.json")).ok())
            .is_some_and(|source| {
                // Serde also accepts a positional sequence for a struct.
                source.trim_start().starts_with('{')
                    && serde_json::from_str::<PackageScope>(&source)
                        .is_ok_and(|package| package.kind == "commonjs")
            }),
        _ => false,
    }
}

/// All exported values must be the declared class. A constructor can return
/// another object or install instance methods, so require the implicit one.
pub(super) fn exported_class(file: &Path, source: &str) -> Option<String> {
    parse_on_worker(file, source, |_, source, allocator| {
        let parsed =
            oxc_parser::Parser::new(allocator, source, oxc_span::SourceType::cjs()).parse();
        if parsed.panicked || !parsed.errors.is_empty() || !plain_class_export(&parsed.program.body)
        {
            return None;
        }
        let Statement::ClassDeclaration(class) = parsed.program.body.first()? else {
            return None;
        };
        if !class.body.body.iter().all(|element| {
            matches!(element, ClassElement::MethodDefinition(method)
                if method.kind == MethodDefinitionKind::Method && !method.r#static
                    && !method.value.r#async && !method.value.generator)
        }) {
            return None;
        }
        let name = class.id.as_ref()?.name.as_str();
        (!wrapper_binding(name)).then(|| name.to_owned())
    })
    .ok()
    .flatten()
}

/// A plain destructure followed by a test (optionally within one describe)
/// whose sole assertion calls a method directly on the new instance. Extra
/// statements could replace the method or select a different receiver.
pub(super) fn direct_receiver(file: &Path, source: &str, local: &str) -> bool {
    if wrapper_binding(local) || matches!(local, "describe" | "test" | "it" | "expect") {
        return false;
    }
    let local = local.to_owned();
    parse_on_worker(file, source, move |_, source, allocator| {
        let parsed =
            oxc_parser::Parser::new(allocator, source, oxc_span::SourceType::cjs()).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return false;
        }
        let [Statement::VariableDeclaration(_), registration] = parsed.program.body.as_slice()
        else {
            return false;
        };
        let registration = callback_statement(registration, &["describe"]).unwrap_or(registration);
        callback_statement(registration, &["test", "it"])
            .and_then(statement_call)
            .is_some_and(|assertion| direct_method_assertion(assertion, &local))
    })
    .unwrap_or(false)
}

// Node evaluates these files inside a function with these five parameters.
// A top-level lexical declaration of one of them prevents the module loading.
fn wrapper_binding(name: &str) -> bool {
    matches!(
        name,
        "require" | "exports" | "module" | "__dirname" | "__filename"
    )
}

fn statement_call<'s, 'a>(statement: &'s Statement<'a>) -> Option<&'s CallExpression<'a>> {
    let Statement::ExpressionStatement(expr) = statement else {
        return None;
    };
    let Expression::CallExpression(call) = &expr.expression else {
        return None;
    };
    Some(call)
}

fn callback_statement<'s, 'a>(
    statement: &'s Statement<'a>,
    globals: &[&str],
) -> Option<&'s Statement<'a>> {
    let call = statement_call(statement)?;
    let Expression::Identifier(id) = &call.callee else {
        return None;
    };
    let [
        Argument::StringLiteral(_),
        Argument::ArrowFunctionExpression(cb),
    ] = call.arguments.as_slice()
    else {
        return None;
    };
    let [body] = cb.body.statements.as_slice() else {
        return None;
    };
    (!call.optional
        && globals.contains(&id.name.as_str())
        && !cb.r#async
        && cb.params.items.is_empty()
        && cb.params.rest.is_none())
    .then_some(body)
}

fn direct_method_assertion(call: &CallExpression<'_>, local: &str) -> bool {
    let Expression::StaticMemberExpression(matcher) = &call.callee else {
        return false;
    };
    let Expression::CallExpression(expect) = &matcher.object else {
        return false;
    };
    let [Argument::CallExpression(actual)] = expect.arguments.as_slice() else {
        return false;
    };
    let Expression::StaticMemberExpression(method) = &actual.callee else {
        return false;
    };
    let Expression::NewExpression(instance) = &method.object else {
        return false;
    };
    !call.optional
        && !matcher.optional
        && !expect.optional
        && !actual.optional
        && !method.optional
        && matcher.property.name == "toBe"
        && matches!(call.arguments.as_slice(), [Argument::NumericLiteral(_)])
        && matches!(&expect.callee, Expression::Identifier(id) if id.name == "expect")
        && matches!(actual.arguments.as_slice(), [Argument::NumericLiteral(_)])
        && matches!(&instance.callee, Expression::Identifier(id) if id.name == local)
        && instance.arguments.is_empty()
}
