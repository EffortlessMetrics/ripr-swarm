//! Function and block bodies where a name is another variable
//! (RIPR-SPEC-0243 rule 19, #22675).

use oxc_ast::ast::{
    ArrowFunctionExpression, BindingPattern, BlockStatement, FormalParameters, Function, Program,
    Statement, VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// Byte ranges where `name` cannot be the top-level binding, because a
/// parameter or a declaration directly in that body takes the name:
///
/// - a parameter: the parameter list and the body;
/// - a variable, function or class declared directly in a function body: the
///   body, not the parameters, whose defaults still see the outer name;
/// - `let`, `const` or a class declared directly in a block: the block. A
///   `var` or a function there also binds outside the block, so it is no
///   reason.
///
/// Every other form (a loop header, a `catch` parameter, a `var` deeper in the
/// body) is left out, and the caller keeps refusing the file.
pub(super) fn inner_name_ranges(program: &Program<'_>, name: &str) -> Vec<std::ops::Range<usize>> {
    let mut finder = Finder {
        name,
        ranges: Vec::new(),
    };
    finder.visit_program(program);
    finder.ranges
}

struct Finder<'n> {
    name: &'n str,
    ranges: Vec<std::ops::Range<usize>>,
}

impl Finder<'_> {
    fn binds(&self, pattern: &BindingPattern<'_>) -> bool {
        pattern
            .get_binding_identifiers()
            .iter()
            .any(|identifier| identifier.name == self.name)
    }

    fn declares(&self, declaration: &VariableDeclaration<'_>) -> bool {
        !declaration.declare
            && declaration
                .declarations
                .iter()
                .any(|declarator| self.binds(&declarator.id))
    }

    fn scope(&mut self, params: &FormalParameters<'_>, body: &oxc_ast::ast::FunctionBody<'_>) {
        let parameter = params.items.iter().any(|item| self.binds(&item.pattern))
            || params
                .rest
                .as_ref()
                .is_some_and(|rest| self.binds(&rest.rest.argument));
        let end = body.span.end as usize;
        if parameter {
            self.ranges.push(params.span.start as usize..end);
        } else if body.statements.iter().any(|statement| match statement {
            Statement::VariableDeclaration(declaration) => self.declares(declaration),
            Statement::FunctionDeclaration(function) => {
                function.body.is_some()
                    && function.id.as_ref().is_some_and(|id| id.name == self.name)
            }
            _ => self.is_class(statement),
        }) {
            self.ranges.push(body.span.start as usize..end);
        }
    }

    fn is_class(&self, statement: &Statement<'_>) -> bool {
        matches!(statement, Statement::ClassDeclaration(class)
            if !class.declare && class.id.as_ref().is_some_and(|id| id.name == self.name))
    }
}

impl<'a> Visit<'a> for Finder<'_> {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(body) = &function.body {
            self.scope(&function.params, body);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.scope(&arrow.params, &arrow.body);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        if block.body.iter().any(|statement| match statement {
            Statement::VariableDeclaration(declaration) => {
                declaration.kind != VariableDeclarationKind::Var && self.declares(declaration)
            }
            _ => self.is_class(statement),
        }) {
            self.ranges
                .push(block.span.start as usize..block.span.end as usize);
        }
        walk::walk_block_statement(self, block);
    }
}
