//! Names a module assigns that could rebind a default-object member (rule 5).

use super::*;
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentTargetPropertyIdentifier, BlockStatement, CatchClause,
    ForInStatement, ForOfStatement, ForStatement, ForStatementInit, ForStatementLeft,
    FormalParameters, Function, FunctionBody, SimpleAssignmentTarget, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::HashSet;

/// Every name the module's statements assign (`name = ...`, `({ name } =
/// ...)`), except a write to a local of an enclosing scope: a parameter of a
/// function, a `let`, `const`, `var` or function declared directly in a
/// function body or block, a `let`/`const`/`var` of a loop head, or a
/// `catch` parameter. Such a local is bound for its whole scope, so the write
/// (`type = type.toLowerCase()` in axios `kindOfTest`, `key = keys[i]` after
/// `let key;` in `forEach`, #21212) rebinds it and never a top-level binding
/// the default object holds. Any other write keeps the name (a `var` declared
/// in a nested block, for example), so the set stays an over-approximation
/// of what could rebind a member.
pub(super) fn module_assigned_names(body: &[Statement<'_>]) -> HashSet<String> {
    let mut assigned = Assigned::default();
    for stmt in body {
        assigned.visit_statement(stmt);
    }
    assigned.names
}

#[derive(Default)]
struct Assigned {
    names: HashSet<String>,
    /// Local names of each enclosing scope, innermost last.
    scopes: Vec<HashSet<String>>,
}

impl Assigned {
    fn record(&mut self, name: &str) {
        if !self.scopes.iter().any(|frame| frame.contains(name)) {
            self.names.insert(name.to_string());
        }
    }

    fn enter(&mut self, params: &FormalParameters<'_>, body: Option<&FunctionBody<'_>>) {
        let mut frame = HashSet::new();
        declared_in(
            body.iter().flat_map(|body| body.statements.iter()),
            true,
            &mut frame,
        );
        for item in &params.items {
            for id in item.pattern.get_binding_identifiers() {
                frame.insert(id.name.to_string());
            }
        }
        if let Some(rest) = &params.rest {
            for id in rest.rest.argument.get_binding_identifiers() {
                frame.insert(id.name.to_string());
            }
        }
        self.scopes.push(frame);
    }
}

impl<'a> Visit<'a> for Assigned {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.enter(&function.params, function.body.as_deref());
        walk::walk_function(self, function, flags);
        self.scopes.pop();
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.enter(&arrow.params, Some(&arrow.body));
        walk::walk_arrow_function_expression(self, arrow);
        self.scopes.pop();
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        let mut frame = HashSet::new();
        declared_in(block.body.iter(), false, &mut frame);
        self.scopes.push(frame);
        walk::walk_block_statement(self, block);
        self.scopes.pop();
    }

    fn visit_for_statement(&mut self, stmt: &ForStatement<'a>) {
        let mut frame = HashSet::new();
        if let Some(ForStatementInit::VariableDeclaration(decl)) = &stmt.init {
            declared_by(decl, false, &mut frame);
        }
        self.scopes.push(frame);
        walk::walk_for_statement(self, stmt);
        self.scopes.pop();
    }

    fn visit_for_in_statement(&mut self, stmt: &ForInStatement<'a>) {
        let mut frame = HashSet::new();
        if let ForStatementLeft::VariableDeclaration(decl) = &stmt.left {
            declared_by(decl, false, &mut frame);
        }
        self.scopes.push(frame);
        walk::walk_for_in_statement(self, stmt);
        self.scopes.pop();
    }

    fn visit_for_of_statement(&mut self, stmt: &ForOfStatement<'a>) {
        let mut frame = HashSet::new();
        if let ForStatementLeft::VariableDeclaration(decl) = &stmt.left {
            declared_by(decl, false, &mut frame);
        }
        self.scopes.push(frame);
        walk::walk_for_of_statement(self, stmt);
        self.scopes.pop();
    }

    fn visit_catch_clause(&mut self, clause: &CatchClause<'a>) {
        let mut frame = HashSet::new();
        if let Some(param) = &clause.param {
            for id in param.pattern.get_binding_identifiers() {
                frame.insert(id.name.to_string());
            }
        }
        self.scopes.push(frame);
        walk::walk_catch_clause(self, clause);
        self.scopes.pop();
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) = target {
            self.record(identifier.name.as_str());
        }
        walk::walk_simple_assignment_target(self, target);
    }

    // `({ extend } = ...)` reaches the identifier without passing through a
    // simple assignment target (#13694 review).
    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.record(property.binding.name.as_str());
        walk::walk_assignment_target_property_identifier(self, property);
    }
}

/// The names `let`, `const` and function declarations directly in
/// `statements` bind, and `var` ones when `with_var` (a function body). A
/// `var` of a block or loop head hoists past it, possibly to the top level,
/// so it binds nothing local there.
fn declared_in<'b, 'a: 'b>(
    statements: impl Iterator<Item = &'b Statement<'a>>,
    with_var: bool,
    frame: &mut HashSet<String>,
) {
    for stmt in statements {
        match stmt {
            Statement::VariableDeclaration(decl) => declared_by(decl, with_var, frame),
            Statement::FunctionDeclaration(func) => {
                if let Some(id) = &func.id {
                    frame.insert(id.name.to_string());
                }
            }
            _ => {}
        }
    }
}

fn declared_by(decl: &VariableDeclaration<'_>, with_var: bool, frame: &mut HashSet<String>) {
    if !with_var && decl.kind == VariableDeclarationKind::Var {
        return;
    }
    for declarator in &decl.declarations {
        for id in declarator.id.get_binding_identifiers() {
            frame.insert(id.name.to_string());
        }
    }
}
