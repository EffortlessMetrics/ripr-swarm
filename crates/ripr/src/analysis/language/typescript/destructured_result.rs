//! An exact assertion on a field destructured from a returned object (#18256).

use super::spread_override_guard::literal_value;
use super::*;

/// A plain const destructure followed by the sole assertion in the same
/// callback. No initializer default, intervening write, nested scope or
/// wrapper call can supply the asserted value. An assertion that `ruled_out`
/// says cannot notice the change is passed over (#21734).
pub(super) fn witnesses(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    field: &TypeScriptChangedField,
    owner: &TypeScriptOwner,
    names: &[&str],
    line_text: &str,
    ruled_out: impl Fn(&TypeScriptAssertion) -> bool,
) -> bool {
    if assertion.oracle_kind != OracleKind::ExactValue
        || !matches!(
            assertion.matcher.as_str(),
            "toBe" | "toEqual" | "toStrictEqual"
        )
        || !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
        || !test.body_text.contains("const")
        || field.key == "__proto__"
    {
        return false;
    }
    let (Some(local), Some(expected), Some(old), Some(new)) = (
        assertion
            .observed_expression
            .as_deref()
            .filter(|s| value_hiding_guard::is_plain_identifier(s)),
        assertion
            .expected_value_or_variant
            .as_deref()
            .and_then(literal_value),
        literal_value(&field.old_value),
        literal_value(&field.value),
    ) else {
        return false;
    };
    if old == new || (expected != old && expected != new) {
        return false;
    }
    let mut passed_over = Vec::new();
    for other in &test.assertions {
        if std::ptr::eq(other, assertion) {
            continue;
        }
        match &other.observed_expression {
            // An `await` in an `async` callback lets other code run first.
            Some(observed) if !observed.contains("await") && ruled_out(other) => {
                passed_over.push(observed.trim().to_owned())
            }
            _ => return false,
        }
    }
    let key = field.key.clone();
    let local = local.to_owned();
    let matcher = assertion.matcher.clone();
    let callee = parse_on_worker(
        &test.file,
        &test.body_text,
        move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let [registration] = parsed.program.body.as_slice() else {
                return None;
            };
            bound_callee(
                helper_inline::test_callback_body_or_async(registration)?,
                source,
                &key,
                &local,
                &matcher,
                &passed_over,
            )
        },
    )
    .ok()
    .flatten();
    callee.is_some_and(|callee| names.contains(&callee.as_str()))
        && returns_changed_field(owner, field, line_text)
}

fn bound_callee(
    statements: &[Statement<'_>],
    source: &str,
    key: &str,
    local: &str,
    matcher: &str,
    passed_over: &[String],
) -> Option<String> {
    let kept: Vec<&Statement<'_>> = statements
        .iter()
        .filter(|statement| !is_passed_over(statement, source, passed_over))
        .collect();
    let [
        Statement::VariableDeclaration(decl),
        Statement::ExpressionStatement(check),
    ] = kept.as_slice()
    else {
        return None;
    };
    let [binding] = decl.declarations.as_slice() else {
        return None;
    };
    let BindingPattern::ObjectPattern(pattern) = &binding.id else {
        return None;
    };
    let Expression::CallExpression(call) = binding.init.as_ref()? else {
        return None;
    };
    let Expression::Identifier(callee) = &call.callee else {
        return None;
    };
    if decl.kind != oxc_ast::ast::VariableDeclarationKind::Const
        || pattern.rest.is_some()
        || call.optional
        || !call
            .arguments
            .iter()
            .all(|arg| literal_value(arg.span().source_text(source)).is_some())
    {
        return None;
    }
    let mut reads_key = false;
    for property in &pattern.properties {
        let property_key = object_binding_key_name(property)?;
        let BindingPattern::BindingIdentifier(id) = &property.value else {
            return None;
        };
        if id.name == callee.name || id.name == "expect" {
            return None;
        }
        reads_key |= property_key == key && id.name == local;
    }
    let Expression::CallExpression(apply) = &check.expression else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &apply.callee else {
        return None;
    };
    let Expression::CallExpression(expect) = &member.object else {
        return None;
    };
    let [value] = apply.arguments.as_slice() else {
        return None;
    };
    if !reads_key
        || apply.optional
        || member.optional
        || expect.optional
        || member.property.name != matcher
        || literal_value(value.span().source_text(source)).is_none()
        || !matches!(&expect.callee, Expression::Identifier(id) if id.name == "expect")
        || !matches!(expect.arguments.as_slice(), [Argument::Identifier(id)] if id.name == local)
    {
        return None;
    }
    Some(callee.name.to_string())
}

/// `expect(<passed over>).<matcher>(<literals>)` as a statement of its own.
fn is_passed_over(statement: &Statement<'_>, source: &str, passed_over: &[String]) -> bool {
    let Statement::ExpressionStatement(check) = statement else {
        return false;
    };
    let Expression::CallExpression(apply) = &check.expression else {
        return false;
    };
    let Expression::StaticMemberExpression(member) = &apply.callee else {
        return false;
    };
    let Expression::CallExpression(expect) = &member.object else {
        return false;
    };
    let literals = |arguments: &[Argument<'_>]| {
        arguments
            .iter()
            .all(|argument| literal_value(argument.span().source_text(source)).is_some())
    };
    let Some((observed, message)) = expect.arguments.split_first() else {
        return false;
    };
    let observed = observed.span().source_text(source).trim();
    matches!(&expect.callee, Expression::Identifier(id) if id.name == "expect")
        && passed_over.iter().any(|text| text == observed)
        && literals(message)
        && literals(&apply.arguments)
}

/// The destructure reads an own data property of the synchronous owner's
/// sole return. In particular, destructuring a Promise reads a different object.
fn returns_changed_field(
    owner: &TypeScriptOwner,
    field: &TypeScriptChangedField,
    line_text: &str,
) -> bool {
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let key = field.key.clone();
    let value = field.value.clone();
    let line = line_text.trim().to_owned();
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let expr = Parser::new(allocator, source, source_type_for(file))
            .parse_expression()
            .ok()?;
        let (params, statements) = match &expr {
            Expression::FunctionExpression(f) if !f.r#async && !f.generator => {
                (&f.params, &f.body.as_ref()?.statements)
            }
            Expression::ArrowFunctionExpression(f) if !f.r#async && !f.expression => {
                (&f.params, &f.body.statements)
            }
            _ => return None,
        };
        if params.rest.is_some()
            || params.items.iter().any(|p| {
                p.initializer.is_some() || !matches!(p.pattern, BindingPattern::BindingIdentifier(_))
            })
        {
            return None;
        }
        let [Statement::ReturnStatement(ret)] = statements.as_slice() else {
            return None;
        };
        let Expression::ObjectExpression(object) = ret.argument.as_ref()?.get_inner_expression()
        else {
            return None;
        };
        let mut found = false;
        for member in &object.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = member else {
                return None;
            };
            if prop.computed || prop.method || prop.kind != oxc_ast::ast::PropertyKind::Init {
                return None;
            }
            if literal_value(prop.value.span().source_text(source)).is_none()
                && !matches!(&prop.value, Expression::Identifier(id) if params.items.iter().any(|p| p.pattern.get_binding_identifier().is_some_and(|param| param.name == id.name)))
            {
                return None;
            }
            if prop.key.static_name().as_deref() == Some(&key) {
                let at = prop.value.span().start as usize;
                let begin = source[..at].rfind('\n').map_or(0, |i| i + 1);
                let end = source[at..].find('\n').map_or(source.len(), |i| i + at);
                if found
                    || source[begin..end].trim() != line
                    || prop.value.span().source_text(source) != value
                {
                    return None;
                }
                found = true;
            }
        }
        Some(found)
    })
    .ok()
    .flatten()
        == Some(true)
}
