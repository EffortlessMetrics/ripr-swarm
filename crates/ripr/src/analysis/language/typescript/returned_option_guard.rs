//! A direct call need not return the edited option fallback as its value (#19164).

use super::*;
use oxc_ast::ast::{Function, LogicalExpression};
use oxc_span::ContentEq;
use oxc_syntax::operator::LogicalOperator;

pub(super) struct Change {
    pub(super) parameter: usize,
    pub(super) reason: &'static str,
}

/// Both versions must be a single direct return of the same option. Read the
/// owner's actual function flags and expression tree rather than looking for
/// `async`, a star or a binary operator in comments, types or string literals.
pub(super) fn read(owner: &TypeScriptOwner, old: &str, new: &str) -> Option<Change> {
    if !old.trim_start().starts_with("return ")
        || !new.trim_start().starts_with("return ")
        || !old.contains("??")
        || !new.contains("??")
    {
        return None;
    }
    let source = format!(
        "function previous() {{\n{old}\n}}\n{}",
        owner.source_text.as_ref()?
    );
    parse_on_worker(&owner.file, &source, |file, text, arena| {
        let tree = Parser::new(arena, text, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return None;
        }
        let [Statement::FunctionDeclaration(before), Statement::FunctionDeclaration(after)] =
            tree.program.body.as_slice()
        else {
            return None;
        };
        let previous = returned_option(before)?;
        let current = returned_option(after)?;
        let Expression::StaticMemberExpression(option) = &current.left else {
            return None;
        };
        if !previous.left.content_eq(&current.left) {
            return None;
        }
        let name = option.object.get_identifier_reference()?.name.as_str();
        let parameter = after.params.items.iter().position(|param| {
            matches!(&param.pattern, BindingPattern::BindingIdentifier(id) if id.name == name)
                && matches!(param.initializer.as_deref(), Some(Expression::ObjectExpression(value)) if value.properties.is_empty())
        })?;
        let (old_value, old_tail) = leading_literal(&previous.right)?;
        let (new_value, new_tail) = leading_literal(&current.right)?;
        if old_value.content_eq(new_value) {
            return None;
        }
        let reason = if after.generator {
            "the direct call returns an iterator and the test does not advance it"
        } else if after.r#async {
            "the direct call returns a promise and the test does not observe its resolved value"
        } else if old_tail || new_tail {
            "a binary operation transforms the fallback before the test observes the return value"
        } else {
            return None;
        };
        Some(Change { parameter, reason })
    })
    .ok()
    .flatten()
}

fn returned_option<'a>(func: &'a Function<'a>) -> Option<&'a LogicalExpression<'a>> {
    let [Statement::ReturnStatement(ret)] = func.body.as_ref()?.statements.as_slice() else {
        return None;
    };
    let Expression::LogicalExpression(expr) = ret.argument.as_ref()? else {
        return None;
    };
    (expr.operator == LogicalOperator::Coalesce).then_some(expr)
}

fn leading_literal<'a>(expr: &'a Expression<'a>) -> Option<(&'a Expression<'a>, bool)> {
    let (literal, tail) = match expr {
        Expression::BinaryExpression(binary) if binary.right.is_literal() => (&binary.left, true),
        _ => (expr, false),
    };
    literal.is_literal().then_some((literal, tail))
}
