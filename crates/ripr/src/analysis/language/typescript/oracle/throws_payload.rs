//! RIPR-SPEC-0243 rule 10 payload forms that pin the thrown message by
//! equality beyond the all-literal `node:assert` object (#17576): a
//! built-in error instance passed to `node:assert` `throws` / `rejects`,
//! and an AVA expectation object that pairs the `message` with an
//! `instanceOf` class.
//!
//! Each reader rebuilds the payload text from the admitted literal spans
//! alone, so no comment or whitespace in the written argument reaches the
//! text-based guard in `error_payload_guard`.

use super::*;

use super::super::error_payload_guard::BUILTIN_ERROR_CLASSES;

/// `node:assert` compares an `Error` instance payload's `name` and
/// `message` (and any own enumerable key) with deep strict equality, so
/// `new TypeError("x")` pins the error as `{ name: "TypeError", message:
/// "x" }` does. Only a built-in class with exactly one string-literal
/// argument is read; a user class may rewrite its message.
pub(super) fn node_assert_error_instance_payload(
    rejects: bool,
    arg: &Argument<'_>,
    source: &str,
) -> Option<TypeScriptErrorPayload> {
    let Argument::NewExpression(construction) = arg else {
        return None;
    };
    let Expression::Identifier(class) = &construction.callee else {
        return None;
    };
    let class = class.name.as_str();
    if !BUILTIN_ERROR_CLASSES.contains(&class) {
        return None;
    }
    let [Argument::StringLiteral(message)] = construction.arguments.as_slice() else {
        return None;
    };
    let message = source.get(message.span.start as usize..message.span.end as usize)?;
    Some(TypeScriptErrorPayload {
        expected: format!("new {class}({message})"),
        kind: if rejects {
            TypeScriptErrorPayloadKind::AssertRejectsObject
        } else {
            TypeScriptErrorPayloadKind::AssertThrowsObject
        },
    })
}

/// An AVA expectation object that pins the message: exactly one plain
/// `message` property holding a string literal, and at most one plain
/// `instanceOf` property naming a class (`instanceOf: TypeError`). Any
/// other key (`is`, `name`, `code`, `any`) is another contract. Returns
/// the rebuilt `{ [instanceOf: X, ]message: "..." }` text.
pub(super) fn ava_message_expectation_text(
    expectation: &Argument<'_>,
    source: &str,
) -> Option<String> {
    let Argument::ObjectExpression(object) = expectation else {
        return None;
    };
    let mut message = None;
    let mut class = None;
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.computed || property.shorthand || property.method {
            return None;
        }
        match (property.key.static_name().as_deref(), &property.value) {
            (Some("message"), Expression::StringLiteral(literal)) if message.is_none() => {
                message = Some(source.get(literal.span.start as usize..literal.span.end as usize)?);
            }
            (Some("instanceOf"), Expression::Identifier(ident))
                if class.is_none()
                    && ident
                        .name
                        .as_str()
                        .chars()
                        .next()
                        .is_some_and(|ch| ch.is_ascii_uppercase()) =>
            {
                class = Some(ident.name.as_str());
            }
            _ => return None,
        }
    }
    let message = message?;
    Some(match class {
        Some(class) => format!("{{ instanceOf: {class}, message: {message} }}"),
        None => format!("{{ message: {message} }}"),
    })
}
