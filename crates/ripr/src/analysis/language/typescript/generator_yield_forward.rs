//! #20485: credit exact-value assertions on values yielded by a local `function*`
//! helper that forwards an owner call into `for (const v of helper(...))` loops.

use super::helper_inline::test_callback_body;
use super::suite_factory::code_bytes;
use super::tests_extract::{identifier_occurrences, word_occurrences};
use oxc_ast::ast::{Argument, Expression, ForStatement, Function, Statement, UnaryOperator};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;

struct ForwardingGenerator {
    name: String,
    params: Vec<String>,
    yield_expr: String,
    declaration: std::ops::Range<usize>,
}

/// Source with each eligible `for (const v of gen(...))` body rewritten to assert
/// on the forwarded owner call, or `None` when nothing qualifies.
pub(crate) fn expand_generator_yield_for_of(
    program: &[Statement<'_>],
    source: &str,
) -> Option<String> {
    if source.contains("\\u") {
        return None;
    }
    let generators = collect_forwarding_generators(program, source)?;
    if generators.is_empty() {
        return None;
    }
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for stmt in program {
        let Some(callback) = test_callback_body(stmt) else {
            continue;
        };
        for statement in callback {
            let Statement::ForOfStatement(for_of) = statement else {
                continue;
            };
            let for_of_start = for_of.span.start as usize;
            if for_of.r#await {
                continue;
            }
            let Some(loop_name) = single_const_binding_name(&for_of.left) else {
                continue;
            };
            let Expression::CallExpression(call) = for_of.right.get_inner_expression() else {
                continue;
            };
            let Expression::Identifier(callee) = call.callee.get_inner_expression() else {
                continue;
            };
            if generator_name_shadowed_before(callback, callee.name.as_str(), for_of_start) {
                continue;
            }
            let Some(helper) = generators
                .iter()
                .find(|forwarder| forwarder.name == callee.name.as_str())
            else {
                continue;
            };
            if !literal_arguments_match_params(call) {
                continue;
            }
            if !for_of_body_only_observes_loop_name(&for_of.body, loop_name) {
                continue;
            }
            let Some(forwarded) = substitute_yield(helper, call, source, loop_name, &for_of.body)
            else {
                continue;
            };
            edits.push((
                for_of.span.start as usize,
                for_of.span.end as usize,
                forwarded,
            ));
        }
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut expanded = source.to_string();
    for (start, end, replacement) in edits {
        expanded.replace_range(start..end, &replacement);
    }
    Some(expanded)
}

fn collect_forwarding_generators(
    program: &[Statement<'_>],
    source: &str,
) -> Option<Vec<ForwardingGenerator>> {
    let mut out = Vec::new();
    for stmt in program {
        let Statement::FunctionDeclaration(function) = stmt else {
            continue;
        };
        let Some(helper) = forwarding_generator_of(function, source) else {
            continue;
        };
        let mentions: Vec<usize> = word_occurrences(source, &helper.name)
            .filter(|at| !helper.declaration.contains(at))
            .collect();
        if mentions.is_empty() {
            continue;
        }
        if !mentions
            .iter()
            .all(|at| call_follows_name(source, *at, &helper.name))
        {
            continue;
        }
        out.push(helper);
    }
    if out.is_empty() { None } else { Some(out) }
}

fn forwarding_generator_of(function: &Function<'_>, source: &str) -> Option<ForwardingGenerator> {
    if !function.generator || function.r#async {
        return None;
    }
    let name = function.id.as_ref()?.name.to_string();
    let body = function.body.as_ref()?;
    if !body.directives.is_empty() {
        return None;
    }
    let params: Vec<String> = function
        .params
        .items
        .iter()
        .map(|param| {
            if param.initializer.is_some() || function.params.rest.is_some() {
                return None;
            }
            super::owners::binding_identifier_name(&param.pattern).map(str::to_string)
        })
        .collect::<Option<_>>()?;
    if params
        .iter()
        .enumerate()
        .any(|(at, param)| params[..at].contains(param))
    {
        return None;
    }
    let (yield_expr, counting_loop_counter) =
        guaranteed_yield_expression(&body.statements, source)?;
    if let Some(counter) = &counting_loop_counter {
        if params.iter().any(|param| param == counter) {
            return None;
        }
        if identifier_occurrences(&yield_expr, counter)
            .next()
            .is_some()
        {
            return None;
        }
    }
    Some(ForwardingGenerator {
        name,
        params,
        yield_expr,
        declaration: function.span.start as usize..function.span.end as usize,
    })
}

fn guaranteed_yield_expression(
    statements: &[Statement<'_>],
    source: &str,
) -> Option<(String, Option<String>)> {
    match statements {
        [Statement::ForStatement(loop_)] => {
            let counter = counting_loop_counter(loop_)?;
            let yield_expr = yield_from_counting_loop(loop_, source)?;
            Some((yield_expr, Some(counter)))
        }
        [Statement::ExpressionStatement(stmt)] => {
            yield_argument_source(&stmt.expression, source).map(|yield_expr| (yield_expr, None))
        }
        [Statement::BlockStatement(block)] if block.body.len() == 1 => {
            guaranteed_yield_expression(&block.body, source)
        }
        _ => None,
    }
}

fn counting_loop_counter(loop_: &ForStatement<'_>) -> Option<String> {
    let init = match loop_.init.as_ref()? {
        oxc_ast::ast::ForStatementInit::VariableDeclaration(decl) => decl,
        _ => return None,
    };
    if init.kind != oxc_ast::ast::VariableDeclarationKind::Let || init.declarations.len() != 1 {
        return None;
    }
    let declarator = init.declarations.first()?;
    super::owners::binding_identifier_name(&declarator.id).map(str::to_string)
}

fn yield_from_counting_loop(loop_: &ForStatement<'_>, source: &str) -> Option<String> {
    let init = match loop_.init.as_ref()? {
        oxc_ast::ast::ForStatementInit::VariableDeclaration(decl) => decl,
        _ => return None,
    };
    if init.kind != oxc_ast::ast::VariableDeclarationKind::Let || init.declarations.len() != 1 {
        return None;
    }
    let declarator = init.declarations.first()?;
    let counter = counting_loop_counter(loop_)?;
    let init_span = declarator.init.as_ref()?.span();
    let init_val = source.get(init_span.start as usize..init_span.end as usize)?;
    if init_val.trim() != "0" {
        return None;
    }
    let test_span = loop_.test.as_ref()?.span();
    let test_text = source.get(test_span.start as usize..test_span.end as usize)?;
    let (op, bound) = loop_bound_test(counter.as_str(), test_text)?;
    if !counting_loop_runs_at_least_once(op, &bound) {
        return None;
    }
    let update_span = loop_.update.as_ref()?.span();
    let update_text = source.get(update_span.start as usize..update_span.end as usize)?;
    if !step_increments_counter(counter.as_str(), update_text) {
        return None;
    }
    let inner = loop_body_statement(&loop_.body)?;
    let Statement::ExpressionStatement(stmt) = inner else {
        return None;
    };
    yield_argument_source(&stmt.expression, source)
}

fn loop_body_statement<'a>(body: &'a Statement<'a>) -> Option<&'a Statement<'a>> {
    match body {
        Statement::ExpressionStatement(_) => Some(body),
        Statement::BlockStatement(block) if block.body.len() == 1 => Some(&block.body[0]),
        _ => None,
    }
}

fn loop_bound_test(counter: &str, test_text: &str) -> Option<(&'static str, String)> {
    let trimmed = test_text.trim();
    let after = trimmed.strip_prefix(counter)?.trim_start();
    for op in ["<=", "<"] {
        if let Some(bound) = after.strip_prefix(op) {
            return Some((op, bound.trim().to_string()));
        }
    }
    None
}

fn counting_loop_runs_at_least_once(op: &str, bound: &str) -> bool {
    let Ok(bound) = bound.parse::<i64>() else {
        return false;
    };
    match op {
        "<" => bound > 0,
        "<=" => bound >= 0,
        _ => false,
    }
}

fn step_increments_counter(counter: &str, update_text: &str) -> bool {
    let compact: String = update_text.chars().filter(|c| !c.is_whitespace()).collect();
    compact == format!("{counter}++")
        || compact == format!("++{counter}")
        || compact == format!("{counter}+=1")
}

fn yield_argument_source(expression: &Expression<'_>, source: &str) -> Option<String> {
    let expression = expression.get_inner_expression();
    let Expression::YieldExpression(yielded) = expression else {
        return None;
    };
    if yielded.delegate {
        return None;
    }
    let arg = yielded.argument.as_ref()?;
    let text = source.get(arg.span().start as usize..arg.span().end as usize)?;
    if !is_forwarded_owner_call(arg) {
        return None;
    }
    Some(text.to_string())
}

fn is_forwarded_owner_call(expression: &Expression<'_>) -> bool {
    match expression.get_inner_expression() {
        Expression::CallExpression(call) => matches!(
            call.callee.get_inner_expression(),
            Expression::Identifier(_)
        ),
        Expression::AwaitExpression(inner) => is_forwarded_owner_call(&inner.argument),
        _ => false,
    }
}

fn single_const_binding_name<'a>(left: &'a oxc_ast::ast::ForStatementLeft<'a>) -> Option<&'a str> {
    let oxc_ast::ast::ForStatementLeft::VariableDeclaration(decl) = left else {
        return None;
    };
    if decl.kind != oxc_ast::ast::VariableDeclarationKind::Const || decl.declarations.len() != 1 {
        return None;
    };
    let declarator = decl.declarations.first()?;
    if declarator.init.is_some() {
        return None;
    };
    super::owners::binding_identifier_name(&declarator.id)
}

fn literal_arguments_match_params(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    if call.optional {
        return false;
    }
    call.arguments
        .iter()
        .all(|arg| arg.as_expression().is_some_and(literal_argument))
}

fn literal_argument(expression: &Expression<'_>) -> bool {
    match expression.get_inner_expression() {
        Expression::NumericLiteral(_) => true,
        Expression::StringLiteral(_) => true,
        Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::UnaryNegation => {
            matches!(
                unary.argument.get_inner_expression(),
                Expression::NumericLiteral(_)
            )
        }
        Expression::BooleanLiteral(_) => true,
        Expression::NullLiteral(_) => true,
        _ => false,
    }
}

fn for_of_body_only_observes_loop_name(body: &Statement<'_>, loop_name: &str) -> bool {
    let mut visitor = LoopBodyObserver {
        loop_name,
        saw_assertion: false,
        bad: false,
    };
    match body {
        Statement::BlockStatement(block) => {
            for stmt in &block.body {
                visitor.visit_statement(stmt);
            }
        }
        statement => visitor.visit_statement(statement),
    }
    visitor.saw_assertion && !visitor.bad
}

struct LoopBodyObserver<'a> {
    loop_name: &'a str,
    saw_assertion: bool,
    bad: bool,
}

impl<'a> Visit<'a> for LoopBodyObserver<'a> {
    fn visit_statement(&mut self, stmt: &Statement<'a>) {
        if matches!(
            stmt,
            Statement::IfStatement(_) | Statement::SwitchStatement(_) | Statement::TryStatement(_)
        ) {
            self.bad = true;
            return;
        }
        walk::walk_statement(self, stmt);
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if matches!(&call.callee, Expression::Identifier(id) if id.name == "expect") {
            match call.arguments.first() {
                Some(Argument::Identifier(id)) => {
                    self.saw_assertion = true;
                    if id.name.as_str() != self.loop_name {
                        self.bad = true;
                    }
                }
                _ => self.bad = true,
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
        if id.name.as_str() == self.loop_name {
            self.bad = true;
        }
        walk::walk_binding_identifier(self, id);
    }

    fn visit_assignment_expression(&mut self, _: &oxc_ast::ast::AssignmentExpression<'a>) {
        self.bad = true;
    }

    fn visit_variable_declarator(&mut self, _: &oxc_ast::ast::VariableDeclarator<'a>) {
        self.bad = true;
    }
}

fn substitute_yield(
    helper: &ForwardingGenerator,
    call: &oxc_ast::ast::CallExpression<'_>,
    source: &str,
    loop_name: &str,
    body: &Statement<'_>,
) -> Option<String> {
    let arguments: Vec<String> = call
        .arguments
        .iter()
        .filter_map(|arg| source.get(arg.span().start as usize..arg.span().end as usize))
        .map(str::trim)
        .map(str::to_string)
        .collect();
    if arguments.len() != helper.params.len() {
        return None;
    }
    let yield_body = &helper.yield_expr;
    let yield_code = code_bytes(yield_body)?;
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for (param, argument) in helper.params.iter().zip(&arguments) {
        if argument != param
            && word_occurrences(yield_body, argument.as_str())
                .next()
                .is_some()
        {
            return None;
        }
        let hits: Vec<usize> = word_occurrences(yield_body, param).collect();
        if hits.len() != identifier_occurrences(yield_body, param).count()
            || hits
                .iter()
                .any(|hit| !yield_code.get(*hit).copied().unwrap_or(false))
        {
            return None;
        }
        for hit in hits {
            let lead = yield_body.get(..hit)?.trim_end();
            let after = yield_body.get(hit + param.len()..)?.trim_start();
            let member_base = after.starts_with('.') && !after.starts_with("..");
            let plain =
                lead.ends_with(['(', ',']) && (member_base || after.starts_with([',', ')']));
            if !plain {
                return None;
            }
            edits.push((hit, hit + param.len(), argument));
        }
    }
    edits.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    let mut forwarded = yield_body.clone();
    for (start, end, replacement) in edits {
        forwarded.replace_range(start..end, replacement);
    }
    let inner = statement_body_source(body, source)?;
    let rewritten = rewrite_identifier(&inner, loop_name, &forwarded, &code_bytes(&inner)?)?;
    Some(rewritten)
}

fn generator_name_shadowed_before(statements: &[Statement<'_>], name: &str, before: usize) -> bool {
    for statement in statements {
        let start = statement.span().start as usize;
        if start >= before {
            continue;
        }
        if generator_shadows_name(statement, name) {
            return true;
        }
    }
    false
}

fn generator_shadows_name(statement: &Statement<'_>, name: &str) -> bool {
    match statement {
        Statement::FunctionDeclaration(function) => {
            function.generator
                && function
                    .id
                    .as_ref()
                    .is_some_and(|id| id.name.as_str() == name)
        }
        Statement::BlockStatement(block) => block
            .body
            .iter()
            .any(|inner| generator_shadows_name(inner, name)),
        _ => false,
    }
}

fn statement_body_source(body: &Statement<'_>, source: &str) -> Option<String> {
    let span = body.span();
    source
        .get(span.start as usize..span.end as usize)
        .map(|text| {
            text.trim()
                .strip_prefix('{')
                .and_then(|inner| inner.strip_suffix('}'))
                .map(str::trim)
                .unwrap_or(text.trim())
                .to_string()
        })
}

fn rewrite_identifier(inner: &str, name: &str, replacement: &str, code: &[bool]) -> Option<String> {
    let hits: Vec<usize> = word_occurrences(inner, name).collect();
    if hits.len() != identifier_occurrences(inner, name).count() {
        return None;
    }
    if hits
        .iter()
        .any(|hit| !code.get(*hit).copied().unwrap_or(false))
    {
        return None;
    }
    let mut edits: Vec<(usize, usize)> = hits
        .into_iter()
        .map(|hit| (hit, hit + name.len()))
        .collect();
    edits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut out = inner.to_string();
    for (start, end) in edits {
        out.replace_range(start..end, replacement);
    }
    Some(out)
}

fn call_follows_name(source: &str, at: usize, name: &str) -> bool {
    source
        .get(at + name.len()..)
        .is_some_and(|after| after.trim_start().starts_with('('))
}

#[cfg(test)]
mod tests;
