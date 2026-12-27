//! A local decorator can preserve a callable or add disjoint methods to a matcher.
use super::*;

pub(super) enum MatcherKey<'a> {
    Named(&'a str),
    Computed(&'a str),
}

pub(super) fn matcher_key<'a>(
    params: &'a FormalParameters<'a>,
    result: Option<&'a Expression<'a>>,
) -> Option<MatcherKey<'a>> {
    let Expression::ObjectExpression(object) = unwrap_type_wrappers(result?) else {
        return None;
    };
    let [ObjectPropertyKind::ObjectProperty(property)] = object.properties.as_slice() else {
        return None;
    };
    match &property.key {
        PropertyKey::StaticIdentifier(id) if !property.computed => {
            Some(MatcherKey::Named(id.name.as_str()))
        }
        PropertyKey::StringLiteral(literal) => Some(MatcherKey::Named(literal.value.as_str())),
        PropertyKey::Identifier(id)
            if property.computed && sole_parameter(params) != Some(id.name.as_str()) =>
        {
            Some(MatcherKey::Computed(id.name.as_str()))
        }
        _ => None,
    }
}

/// A singleton matcher property has to survive the decoration. A named property
/// must differ from every added name. A computed imported key needs evidence
/// from its own module that it is a symbol; carry that obligation to relation lookup.
pub(super) fn decorator<'a>(
    name: &str,
    wrapper: &ModuleNode<'_>,
    inner: &ModuleNode<'a>,
    imports: &[TypeScriptImport],
) -> Option<CallbackDecorator> {
    let added = wrapper.decorated_keys.as_ref()?;
    let symbol_import = match inner.callback_result? {
        CallbackProductKind::Callback => {
            // Assigning one of these function properties throws before a consumer
            // can receive the decorated callback.
            if added
                .iter()
                .any(|name| matches!(*name, "name" | "length" | "caller" | "arguments"))
            {
                return None;
            }
            None
        }
        CallbackProductKind::MatcherObject => match inner.matcher_key.as_ref()? {
            MatcherKey::Named(key) if !added.contains(key) => None,
            MatcherKey::Computed(key) => {
                let mut matching = imports
                    .iter()
                    .filter(|import| !import.namespace && import.local == *key);
                let import = matching.next()?;
                if matching.next().is_some() {
                    return None;
                }
                Some((import.source.clone(), import.imported.clone()?))
            }
            _ => return None,
        },
    };
    Some(CallbackDecorator {
        name: name.to_owned(),
        symbol_import,
    })
}

/// Only arrows closing over the target can decorate it. Refuse getters,
/// spreads, computed keys and expressions which can run during the assignment.
pub(super) fn decorated_keys<'a>(
    params: &'a FormalParameters<'a>,
    result: Option<&'a Expression<'a>>,
) -> Option<Vec<&'a str>> {
    let param = sole_parameter(params)?;
    let Expression::CallExpression(call) = unwrap_type_wrappers(result?) else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let [
        Argument::Identifier(target),
        Argument::ObjectExpression(methods),
    ] = call.arguments.as_slice()
    else {
        return None;
    };
    if call.optional
        || member.optional
        || member.property.name != "assign"
        || !matches!(&member.object, Expression::Identifier(id) if id.name == "Object")
        || target.name != param
    {
        return None;
    }
    methods
        .properties
        .iter()
        .map(|item| {
            let ObjectPropertyKind::ObjectProperty(prop) = item else {
                return None;
            };
            let PropertyKey::StaticIdentifier(key) = &prop.key else {
                return None;
            };
            if prop.computed
                || key.name == "__proto__"
                || !matches!(&prop.value, Expression::ArrowFunctionExpression(_))
            {
                return None;
            }
            let mut references = References::default();
            references.visit_expression(&prop.value);
            (references.referenced.contains(&param) && !references.bound.contains(param))
                .then_some(key.name.as_str())
        })
        .collect()
}
