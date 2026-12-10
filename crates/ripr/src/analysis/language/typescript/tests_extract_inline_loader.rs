//! Current-file literal loads made by an inline Node `createRequire` (#13750).

use super::{TypeScriptImport, collect_registration_scope_names};
use crate::analysis::language::typescript::admission::{
    current_module_loader_base, node_create_require_import,
};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

pub(super) fn record(
    body: &[Statement<'_>],
    imports: &[TypeScriptImport],
    loads: &mut Vec<String>,
) {
    for import in imports
        .iter()
        .filter(|import| node_create_require_import(import))
    {
        let mut scan = Scan {
            local: &import.local,
            loads,
        };
        for statement in body {
            scan.visit_statement(statement);
        }
    }
}

struct Scan<'s> {
    local: &'s str,
    loads: &'s mut Vec<String>,
}

impl Scan<'_> {
    fn bound_in(&self, statements: &[Statement<'_>]) -> bool {
        let mut names = Vec::new();
        collect_registration_scope_names(statements, &mut names, true);
        names.iter().any(|name| name == self.local)
    }

    fn pattern_binds(&self, pattern: &BindingPattern<'_>) -> bool {
        pattern
            .get_binding_identifiers()
            .iter()
            .any(|id| id.name == self.local)
    }

    fn params_bind(&self, params: &FormalParameters<'_>) -> bool {
        params
            .items
            .iter()
            .any(|param| self.pattern_binds(&param.pattern))
            || params
                .rest
                .as_ref()
                .is_some_and(|rest| self.pattern_binds(&rest.rest.argument))
    }
}

impl<'a> Visit<'a> for Scan<'_> {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if !function.id.as_ref().is_some_and(|id| id.name == self.local)
            && !self.params_bind(&function.params)
        {
            walk::walk_function(self, function, flags);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if !self.params_bind(&arrow.params) {
            walk::walk_arrow_function_expression(self, arrow);
        }
    }

    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        if !self.bound_in(&body.statements) {
            walk::walk_function_body(self, body);
        }
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        if !self.bound_in(&block.body) {
            walk::walk_block_statement(self, block);
        }
    }

    fn visit_catch_clause(&mut self, clause: &CatchClause<'a>) {
        if !clause
            .param
            .as_ref()
            .is_some_and(|param| self.pattern_binds(&param.pattern))
        {
            walk::walk_catch_clause(self, clause);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::CallExpression(factory) = &call.callee
            && matches!(&factory.callee, Expression::Identifier(id) if id.name == self.local)
            && current_module_loader_base(factory)
            && let [Argument::StringLiteral(specifier)] = call.arguments.as_slice()
            && !self
                .loads
                .iter()
                .any(|load| load == specifier.value.as_str())
        {
            self.loads.push(specifier.value.to_string());
        }
        walk::walk_call_expression(self, call);
    }
}
