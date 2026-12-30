//! Whether one call of a function leaves out a field the function destructures
//! from an object parameter (#20706).

use super::*;
use oxc_ast::ast::{ObjectExpression, ObjectPropertyKind};

/// Whether `arguments`, one call of `owner`, leave `field` of the object at
/// `index` undefined. An absent or `undefined` argument takes the parameter's
/// own default. Anything not written out as an object literal with plain keys
/// is not known to omit the field, so it reads `false`.
pub(super) fn call_omits_field(
    owner: &TypeScriptOwner,
    arguments: &[String],
    index: usize,
    field: &str,
) -> bool {
    match arguments.get(index).map(|text| text.trim()) {
        Some(text) if text != "undefined" => {
            parsed(text, |value| literal_omits_field(value, field))
        }
        _ => {
            !arguments
                .iter()
                .any(|text| text.trim_start().starts_with("..."))
                && default_omits_field(owner, index, field)
        }
    }
}

/// Whether the parameter at `index` leaves `field` undefined when the call
/// passes nothing there.
fn default_omits_field(owner: &TypeScriptOwner, index: usize, field: &str) -> bool {
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    parsed(source, |function| {
        let params = match unwrap_type_wrappers(function) {
            Expression::FunctionExpression(function) => &function.params,
            Expression::ArrowFunctionExpression(arrow) => &arrow.params,
            _ => return false,
        };
        params.items.get(index).is_some_and(|param| {
            param
                .initializer
                .as_ref()
                .is_none_or(|default| literal_omits_field(default, field))
        })
    })
}

/// Read `text` as one expression; `false` when it is none.
fn parsed(text: &str, read: impl FnOnce(&Expression<'_>) -> bool) -> bool {
    let text = format!("({text}\n)");
    let allocator = Allocator::default();
    Parser::new(&allocator, &text, SourceType::ts())
        .parse_expression()
        .or_else(|_| Parser::new(&allocator, &text, SourceType::tsx()).parse_expression())
        .is_ok_and(|expression| read(&expression))
}

fn literal_omits_field(value: &Expression<'_>, field: &str) -> bool {
    match unwrap_type_wrappers(value) {
        Expression::ObjectExpression(object) => object_omits_field(object, field),
        _ => false,
    }
}

fn object_omits_field(object: &ObjectExpression<'_>, field: &str) -> bool {
    object.properties.iter().all(|property| {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return false;
        };
        property.key.static_name().is_some_and(|name| {
            name != field
                || matches!(&property.value, Expression::Identifier(id) if id.name == "undefined")
        })
    })
}
