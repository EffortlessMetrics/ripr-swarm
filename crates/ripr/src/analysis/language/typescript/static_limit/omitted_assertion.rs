//! #6594. Disclose an unsupported assertion in a simple test without
//! inserting it into the test's oracle list or granting callback execution.

use super::*;
use oxc_ast::ast::CallExpression;

pub(super) fn limitation(
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
) -> Option<TypeScriptNamedLimitation> {
    let body = &test.body_text;
    if !body.contains("expect") || !body.contains(&owner.name) {
        return None;
    }
    let chai = body.contains(".be")
        && test.imports_in_file.iter().any(|import| {
            import.source == "chai"
                && import.local == "expect"
                && import.imported.as_deref() == Some("expect")
        })
        && !test
            .type_only_import_locals
            .iter()
            .any(|name| name == "expect");
    if !chai && !body.contains("waitFor") {
        return None;
    }
    if test
        .scope_bindings
        .iter()
        .any(|binding| !binding.file_level && matches!(binding.name.as_str(), "expect" | "waitFor"))
    {
        return None;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, body, source_type_for(&test.file)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let Expression::CallExpression(registration) = only_expression(&parsed.program.body)? else {
        return None;
    };
    let [_, callback] = registration.arguments.as_slice() else {
        return None;
    };
    let statement = arrow_expression(callback)?;
    let (chain, nested) = if let Expression::AwaitExpression(wait) = statement {
        let call = named_call(&wait.argument, "waitFor")?;
        let [callback] = call.arguments.as_slice() else {
            return None;
        };
        (arrow_expression(callback)?, true)
    } else {
        (statement, false)
    };
    let Expression::CallExpression(assertion) = chain else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &assertion.callee else {
        return None;
    };
    let terminal = member.property.name.as_str();
    let (expect, name, reason, route) = if nested {
        if matches!(oracle_for_matcher(terminal).0, OracleKind::Unknown) {
            return None;
        }
        (
            &member.object,
            "typescript_test_extraction_partial",
            "the assertion inside the awaited `waitFor` callback was not collected, so its effect on the test is unknown".to_string(),
            "analysis/typescript-test-extraction-shapes",
        )
    } else if chai && matches!(terminal, "a" | "an") {
        let Expression::StaticMemberExpression(be) = &member.object else {
            return None;
        };
        let Expression::StaticMemberExpression(to) = &be.object else {
            return None;
        };
        if be.property.name != "be" || to.property.name != "to" {
            return None;
        }
        (
            &to.object,
            "typescript_custom_matcher_unresolved",
            format!(
                "the adapter does not classify the Chai type check `.to.be.{terminal}(...)` as an oracle"
            ),
            "analysis/typescript-custom-matcher-resolution",
        )
    } else {
        return None;
    };
    let call = named_call(expect, "expect")?;
    let [Argument::CallExpression(observed)] = call.arguments.as_slice() else {
        return None;
    };
    if !matches!(&observed.callee, Expression::Identifier(id) if id.name.as_str() == owner.name) {
        return None;
    }
    let line = test.factory_call_line.unwrap_or_else(|| {
        test.line
            + body[..call.span.start as usize]
                .bytes()
                .filter(|b| *b == b'\n')
                .count()
    });
    Some(TypeScriptNamedLimitation {
        name,
        sample_source: format!("{}:{line}", normalized_path(&test.file)),
        why_not_actionable: reason,
        repair_route: route,
    })
}

fn only_expression<'a>(statements: &'a [Statement<'a>]) -> Option<&'a Expression<'a>> {
    let [Statement::ExpressionStatement(stmt)] = statements else {
        return None;
    };
    Some(&stmt.expression)
}

fn arrow_expression<'a>(callback: &'a Argument<'a>) -> Option<&'a Expression<'a>> {
    let Argument::ArrowFunctionExpression(arrow) = callback else {
        return None;
    };
    if !arrow.params.items.is_empty() || arrow.params.rest.is_some() {
        return None;
    }
    only_expression(&arrow.body.statements)
}

fn named_call<'a>(expr: &'a Expression<'a>, name: &str) -> Option<&'a CallExpression<'a>> {
    let Expression::CallExpression(call) = expr else {
        return None;
    };
    matches!(&call.callee, Expression::Identifier(id) if id.name.as_str() == name).then_some(call)
}
