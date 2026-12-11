//! Literal separator edits in a returned Array.join (#17497).

use super::*;
use oxc_ast::ast::{TSType, TSTypeOperatorOperator};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Change {
    fallback_parameter: Option<usize>,
    old: String,
    new: String,
}

impl Change {
    pub(super) fn limitation(&self, owner: &str) -> String {
        let fallback = if self.fallback_parameter.is_some() {
            " with the separator fallback active"
        } else {
            ""
        };
        format!(
            "The changed separator in `{owner}` appears between elements. ripr could not match a related assertion to the joined value of at least two known strings{fallback}."
        )
    }

    pub(super) fn witnessed(
        &self,
        args: &[String],
        array: usize,
        assertion: &TypeScriptAssertion,
        test: &TypeScriptTest,
    ) -> bool {
        if assertion.oracle_kind != OracleKind::ExactValue
            || self.fallback_parameter.is_some_and(|i| {
                args.get(i).is_some_and(|arg| match arg.trim() {
                    "null" | "void 0" => false,
                    "undefined" => {
                        test.imports_in_file
                            .iter()
                            .any(|import| import.local == "undefined")
                            || test
                                .scope_bindings
                                .iter()
                                .any(|binding| binding.name == "undefined")
                            || local_identifier_declared_in_test_body(&test.body_text, "undefined")
                    }
                    _ => true,
                })
            })
        {
            return false;
        }
        let (Some(input), Some(expected)) = (
            args.get(array),
            assertion.expected_value_or_variant.as_deref(),
        ) else {
            return false;
        };
        let Some(expected) = plain_string(expected) else {
            return false;
        };
        let Some(inner) = input
            .trim()
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
        else {
            return false;
        };
        let Some(elements) = balanced_call_arguments(&format!("{inner})")) else {
            return false;
        };
        let equals_join = |separator: &str| {
            let mut remaining = expected;
            for (index, element) in elements.iter().enumerate() {
                if index > 0 {
                    remaining = remaining.strip_prefix(separator)?;
                }
                remaining = remaining.strip_prefix(plain_string(element)?)?;
            }
            Some(remaining.is_empty())
        };
        elements.len() >= 2
            && (equals_join(&self.old) == Some(true) || equals_join(&self.new) == Some(true))
    }
}

/// Unescaped source bytes agree with their JavaScript string value.
fn plain_string(s: &str) -> Option<&str> {
    let s = s.trim();
    let quote = s.chars().next().filter(|ch| matches!(ch, '\'' | '"'))?;
    let value = s.strip_prefix(quote)?.strip_suffix(quote)?;
    (!value.contains([quote, '\\', '\n', '\r'])).then_some(value)
}

pub(super) fn changed(
    old_line: &str,
    new_line: &str,
    owner: &TypeScriptOwner,
) -> Option<(usize, Change)> {
    if !old_line.contains("join") || !new_line.contains("join") || old_line == new_line {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let old_line = old_line.to_string();
    let new_line = new_line.to_string();
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let expr = Parser::new(allocator, source, source_type_for(file))
            .parse_expression()
            .ok()?;
        let (params, expr) = match &expr {
            Expression::FunctionExpression(f) if !f.generator && !f.r#async => {
                (&f.params, sole_return(&f.body.as_ref()?.statements)?)
            }
            Expression::ArrowFunctionExpression(f) if !f.r#async => (
                &f.params,
                f.get_expression()
                    .or_else(|| sole_return(&f.body.statements))?,
            ),
            _ => return None,
        };
        // Defaults may replace an omitted joiner or mutate the array before the return.
        if params.rest.is_some()
            || params.items.iter().any(|p| {
                p.initializer.is_some()
                    || !matches!(p.pattern, BindingPattern::BindingIdentifier(_))
            })
        {
            return None;
        }
        let parameter = |name: &str| {
            params.items.iter().position(|p| {
                p.pattern
                    .get_binding_identifier()
                    .is_some_and(|id| id.name == name)
            })
        };
        let Expression::CallExpression(call) = expr.get_inner_expression() else {
            return None;
        };
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return None;
        };
        let Expression::Identifier(receiver) = &member.object else {
            return None;
        };
        if call.optional || member.optional || member.property.name != "join" {
            return None;
        }
        // A user-defined receiver may observe the separator regardless of its length.
        // Limit the Array.join reading to the built-in string-array type.
        let array = parameter(receiver.name.as_str())?;
        let annotation = &params.items[array]
            .type_annotation
            .as_ref()?
            .type_annotation;
        let annotation = match annotation {
            TSType::TSTypeOperatorType(operator) if operator.operator == TSTypeOperatorOperator::Readonly => &operator.type_annotation,
            other => other,
        };
        if !matches!(annotation, TSType::TSArrayType(array) if matches!(array.element_type, TSType::TSStringKeyword(_))) {
            return None;
        }
        let [separator] = call.arguments.as_slice() else {
            return None;
        };
        let (fallback_parameter, literal) = match separator.as_expression()?.get_inner_expression()
        {
            Expression::StringLiteral(literal) => (None, literal),
            Expression::LogicalExpression(logical)
                if logical.operator == oxc_syntax::operator::LogicalOperator::Coalesce =>
            {
                let (Expression::Identifier(joiner), Expression::StringLiteral(literal)) =
                    (&logical.left, &logical.right)
                else {
                    return None;
                };
                (Some(parameter(joiner.name.as_str())?), literal)
            }
            _ => return None,
        };
        // Anchor the edited bytes to this literal's file line, including a declaration
        // prefix (e.g. "export ") outside the captured owner span.
        let start = literal.span.start as usize;
        let end = literal.span.end as usize;
        let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = source[end..].find('\n').map_or(source.len(), |at| end + at);
        let prefix = new_line.strip_suffix(source[line_start..line_end].trim_end_matches('\r'))?;
        let before = format!("{prefix}{}", &source[line_start..start]);
        let after = source[end..line_end].trim_end_matches('\r');
        let old = plain_string(old_line.strip_prefix(&before)?.strip_suffix(after)?)?;
        let new = plain_string(&source[start..end])?;
        (old != new).then_some((
            array,
            Change {
                fallback_parameter,
                old: old.to_owned(),
                new: new.to_owned(),
            },
        ))
    })
    .ok()
    .flatten()
}

fn sole_return<'s, 'a>(statements: &'s [Statement<'a>]) -> Option<&'s Expression<'a>> {
    let [Statement::ReturnStatement(ret)] = statements else {
        return None;
    };
    ret.argument.as_ref()
}
