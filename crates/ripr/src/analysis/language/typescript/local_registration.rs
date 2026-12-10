//! A call of a local Vitest suite factory can identify the imported function
//! exercised by its generated tests even when their titles and rows are dynamic.

use super::*;
use oxc_ast::ast::{Argument, CallExpression, Declaration, Function, Program};
use oxc_ast_visit::{Visit, walk};
use std::collections::BTreeMap;

#[derive(Default)]
struct Uses {
    bindings: usize,
    references: usize,
    direct_calls: usize,
    table_normalization_uses: usize,
}

#[derive(Default)]
struct Identities(BTreeMap<String, Uses>);

impl<'a> Visit<'a> for Identities {
    fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.0.entry(id.name.to_string()).or_default().bindings += 1;
    }
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        self.0.entry(id.name.to_string()).or_default().references += 1;
    }
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !call.optional
            && let Expression::Identifier(id) = call.callee.get_inner_expression()
        {
            self.0.entry(id.name.to_string()).or_default().direct_calls += 1;
        }
        if let [Argument::Identifier(arg)] = call.arguments.as_slice()
            && (call.callee.is_specific_member_access("Array", "isArray")
                || call.callee.is_specific_member_access("Object", "entries"))
        {
            self.0
                .entry(arg.name.to_string())
                .or_default()
                .table_normalization_uses += 1;
        }
        walk::walk_call_expression(self, call);
    }
    fn visit_assignment_expression(&mut self, assignment: &oxc_ast::ast::AssignmentExpression<'a>) {
        use oxc_ast::ast::AssignmentTarget;
        use oxc_syntax::operator::AssignmentOperator;
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &assignment.left
            && assignment.operator == AssignmentOperator::Assign
            && let Expression::CallExpression(map) = assignment.right.get_inner_expression()
            && !map.optional
            && let Expression::StaticMemberExpression(method) = &map.callee
            && method.property.name == "map"
            && let Expression::CallExpression(entries) = &method.object
            && entries
                .callee
                .is_specific_member_access("Object", "entries")
            && matches!(entries.arguments.as_slice(), [Argument::Identifier(arg)] if arg.name == id.name)
        {
            self.0
                .entry(id.name.to_string())
                .or_default()
                .table_normalization_uses += 1;
        }
        walk::walk_assignment_expression(self, assignment);
    }
}

fn local_function<'a>(stmt: &'a Statement<'a>) -> Option<&'a Function<'a>> {
    match stmt {
        Statement::FunctionDeclaration(function) => Some(function),
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::FunctionDeclaration(function)) => Some(function),
            _ => None,
        },
        _ => None,
    }
}

// These statements can configure a table before registration. Do not walk
// past a return, throw, unrelated loop or another control transfer.
fn setup(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::VariableDeclaration(_) => true,
        Statement::ExpressionStatement(expr) => {
            matches!(expr.expression, Expression::AssignmentExpression(_))
        }
        Statement::BlockStatement(block) => block.body.iter().all(setup),
        Statement::IfStatement(branch) => {
            setup(&branch.consequent) && branch.alternate.as_ref().is_none_or(setup)
        }
        _ => false,
    }
}

fn bare_call<'a>(stmt: &'a Statement<'a>) -> Option<(&'a str, &'a CallExpression<'a>)> {
    let call = statement_call(stmt)?;
    let Expression::Identifier(id) = &call.callee else {
        return None;
    };
    (!call.optional).then_some((id.name.as_str(), call))
}

// Follow only evaluation of a call, its ordinary arguments and its receiver.
// Branches, optional chains, lazy callbacks and method names supply no call.
fn evaluates(expression: &Expression<'_>, name: &str) -> bool {
    match expression.get_inner_expression() {
        Expression::CallExpression(call) if !call.optional => {
            matches!(call.callee.get_inner_expression(), Expression::Identifier(id) if id.name == name)
                || evaluates(&call.callee, name)
                || call
                    .arguments
                    .iter()
                    .filter_map(Argument::as_expression)
                    .any(|arg| evaluates(arg, name))
        }
        Expression::StaticMemberExpression(member) if !member.optional => {
            evaluates(&member.object, name)
        }
        _ => false,
    }
}

fn plain_callback(call: &CallExpression<'_>) -> bool {
    match call.arguments.get(1) {
        Some(Argument::ArrowFunctionExpression(arrow)) => {
            !arrow.r#async && arrow.params.items.is_empty() && arrow.params.rest.is_none()
        }
        Some(Argument::FunctionExpression(function)) => {
            !function.r#async
                && !function.generator
                && function.params.items.is_empty()
                && function.params.rest.is_none()
        }
        _ => false,
    }
}

fn callback_calls(call: &CallExpression<'_>, param: &str) -> bool {
    let Some(body) = call
        .arguments
        .get(1)
        .and_then(function_body_statements_from_argument)
    else {
        return false;
    };
    for stmt in body {
        match stmt {
            Statement::ExpressionStatement(statement)
                if evaluates(&statement.expression, param) =>
            {
                return true;
            }
            Statement::ExpressionStatement(_) | Statement::VariableDeclaration(_) => {}
            _ => break,
        }
    }
    false
}

struct Suite<'a> {
    name: &'a str,
    params: Vec<&'a str>,
    table_slot: usize,
    guard: String,
    registrations: &'a [Statement<'a>],
}

impl<'a> Suite<'a> {
    fn from_function(function: &'a Function<'a>, source: &SourceText<'_>) -> Option<Self> {
        let name = function.id.as_ref()?.name.as_str();
        if function.generator || function.r#async || function.params.rest.is_some() {
            return None;
        }
        let (suite, before) = function.body.as_ref()?.statements.split_last()?;
        let ("describe", describe) = bare_call(suite)? else {
            return None;
        };
        if !before.iter().all(setup) || describe.arguments.len() != 2 || !plain_callback(describe) {
            return None;
        }
        let (_, suite_body) = describe_body_from_statement(suite, source, None)?;
        let (loop_stmt, before) = suite_body.split_last()?;
        let Statement::ForOfStatement(for_of) = loop_stmt else {
            return None;
        };
        let Expression::Identifier(rows) = for_of.right.get_inner_expression() else {
            return None;
        };
        if !before.iter().all(setup) {
            return None;
        }
        let (guard, _, registrations) = unprovable_loop_body(loop_stmt, source)?;
        let params = function
            .params
            .items
            .iter()
            .map(|parameter| {
                if parameter.initializer.is_some() {
                    return None;
                }
                owners::binding_identifier_name(&parameter.pattern)
            })
            .collect::<Option<Vec<_>>>()?;
        let table_slot = params.iter().position(|p| *p == rows.name)?;
        Some(Self {
            name,
            params,
            table_slot,
            guard,
            registrations,
        })
    }

    fn registration(
        &self,
        param: &str,
        from_runner: impl Fn(&str) -> bool,
    ) -> Option<&'a Statement<'a>> {
        for stmt in self.registrations {
            if setup(stmt) {
                continue;
            }
            let (runner @ ("it" | "test"), call) = bare_call(stmt)? else {
                return None;
            };
            if !from_runner(runner) || !plain_callback(call) || call.arguments.len() != 2 {
                return None;
            }
            if callback_calls(call, param) {
                return Some(stmt);
            }
        }
        None
    }

    fn imported_argument(
        &self,
        call: &'a CallExpression<'a>,
        slot: usize,
        imports: &[TypeScriptImport],
    ) -> Option<&'a str> {
        if call.arguments.len() != self.params.len()
            || call
                .arguments
                .iter()
                .any(|arg| matches!(arg, Argument::SpreadElement(_)))
        {
            return None;
        }
        let Argument::Identifier(actual) = call.arguments.get(slot)? else {
            return None;
        };
        let name = actual.name.as_str();
        if is_empty_literal(call.arguments[self.table_slot].as_expression()?) {
            return None;
        }
        imports
            .iter()
            .any(|i| {
                i.local == name && !i.namespace && i.source.starts_with('.') && i.imported.is_some()
            })
            .then_some(name)
    }
}

impl Identities {
    fn unique(&self, name: &str) -> bool {
        self.0.get(name).is_some_and(|u| u.bindings == 1)
    }

    // The loop reads its table parameter. Additional uses may inspect or
    // normalize its entries, but cannot empty it, replace it or expose it
    // to another function before registration.
    fn table_reaches_loop(&self, name: &str) -> bool {
        self.0.get(name).is_some_and(|u| {
            u.bindings == 1
                && u.references == 1 + u.table_normalization_uses
                && (u.table_normalization_uses == 0
                    || ["Array", "Object"]
                        .iter()
                        .all(|global| self.0.get(*global).is_none_or(|u| u.bindings == 0)))
        })
    }

    fn called_only(&self, name: &str) -> bool {
        self.0
            .get(name)
            .is_some_and(|u| u.bindings == 1 && u.references > 0 && u.references == u.direct_calls)
    }
}

pub(super) fn collect<'a>(
    program: &'a Program<'a>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &[TypeScriptImport],
    scope: &TestScope,
    tests: &mut Vec<TypeScriptTest>,
) {
    let from_vitest = |name: &str| {
        imports
            .iter()
            .any(|i| i.source == "vitest" && i.local == name && i.imported.as_deref() == Some(name))
    };
    if !from_vitest("describe") {
        return;
    }
    let identities = std::cell::OnceCell::new();
    for suite in program
        .body
        .iter()
        .filter_map(local_function)
        .filter_map(|f| Suite::from_function(f, source))
    {
        let uses = identities.get_or_init(|| {
            let mut index = Identities::default();
            index.visit_program(program);
            index
        });
        if !uses.called_only("describe")
            || !uses.table_reaches_loop(suite.params[suite.table_slot])
            || !uses.unique(suite.name)
            || uses.0.contains_key("eval")
        {
            continue;
        }
        let calls: Vec<_> = program
            .body
            .iter()
            .filter_map(bare_call)
            .filter(|(name, _)| *name == suite.name)
            .map(|(_, call)| call)
            .collect();
        if calls.is_empty() || uses.0[suite.name].references != calls.len() {
            continue;
        }
        for (slot, param) in suite.params.iter().enumerate() {
            if !uses.called_only(param) {
                continue;
            }
            let Some(stmt) =
                suite.registration(param, |name| from_vitest(name) && uses.called_only(name))
            else {
                continue;
            };
            let Some(template) = test_from_statement(
                stmt,
                file,
                source,
                &[],
                &scope.assertion_bindings,
                &[],
                None,
            ) else {
                continue;
            };
            for call in &calls {
                let Some(arg) = suite.imported_argument(call, slot, imports) else {
                    continue;
                };
                let mut test = template.clone();
                test.line = source.line_for_offset(call.span.start as usize);
                test.name = format!("{} ({} tests)", suite.name, arg);
                test.local_name = test.name.clone();
                // Keep the source registration for display; the reach view
                // binds the invoked parameter to the import at this invocation.
                test.body_text =
                    source[call.span.start as usize..call.span.end as usize].to_string();
                test.reach_body_text = Some(format!("{arg}()"));
                test.assertions.clear();
                test.assertion_admission = TypeScriptAssertionAdmission::Unresolved;
                test.conditional_registration = Some(suite.guard.clone());
                test.factory_call_line = Some(test.line);
                tests.push(test);
            }
        }
    }
}
