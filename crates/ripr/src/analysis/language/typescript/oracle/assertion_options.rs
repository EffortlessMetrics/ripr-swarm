//! #21841: tape and tap take `{ skip, todo }` options after an assertion's
//! message. A skipped check is not evaluated and a todo check may fail without
//! failing the run, so such an assertion is no oracle.

use super::*;

/// How many leading arguments of a context assertion are values it checks.
/// The message follows them, then the options.
fn value_arguments(method: &str) -> usize {
    match method {
        "pass" | "fail" => 0,
        "true" | "false" | "truthy" | "falsy" | "assert" | "ok" | "notOk" | "snapshot" => 1,
        _ => 2,
    }
}

/// Whether the options after a context assertion's checked values may switch
/// it off. An object among the checked values (`t.deepEqual(f(), { skip: true
/// })`) is data. Only an object literal in the message place is read as
/// options, since a name or a call there is ordinarily the message. After the
/// message anything unreadable refuses, and so does a spread argument, whose
/// length is unknown.
pub(super) fn switch_off(method: &str, arguments: &[Argument<'_>]) -> bool {
    let message = value_arguments(method);
    arguments.iter().enumerate().any(|(index, argument)| {
        let Some(value) = argument.as_expression() else {
            return true;
        };
        if index < message {
            return false;
        }
        match value.get_inner_expression() {
            Expression::ObjectExpression(options) => !options.properties.iter().all(|property| {
                super::tests_extract::declaration_option_property_is_active(property, true, false)
            }),
            Expression::StringLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) => false,
            Expression::Identifier(name) if name.name == "undefined" => false,
            _ => index > message,
        }
    })
}
