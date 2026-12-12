//! Writes that can replace a module's live callable binding.
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentTargetPropertyIdentifier, BindingPattern, CatchParameter,
    Class, Expression, FormalParameters, Function, FunctionBody, IdentifierReference, Program,
    SimpleAssignmentTarget, VariableDeclaration,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::{ScopeFlags, ScopeId};
use std::cell::Cell;
use std::collections::HashSet;

#[derive(Default)]
struct Frame<'a> {
    locals: HashSet<&'a str>,
    writes: HashSet<&'a str>,
    var_scope: bool,
}

#[derive(Default)]
struct Scan<'a> {
    frames: Vec<Frame<'a>>,
    module_writes: HashSet<&'a str>,
    unknown_target: bool,
}

pub(super) fn module_writes<'a>(program: &'a Program<'a>) -> Option<HashSet<&'a str>> {
    let mut scan = Scan::default();
    scan.visit_program(program);
    (!scan.unknown_target).then_some(scan.module_writes)
}

impl<'a> Scan<'a> {
    fn write(&mut self, id: &IdentifierReference<'a>) {
        if let Some(scope) = self.frames.last_mut() {
            scope.writes.insert(id.name.as_str());
        }
    }

    fn bind(&mut self, pattern: &BindingPattern<'a>) {
        if let Some(scope) = self.frames.last_mut() {
            scope.locals.extend(
                pattern
                    .get_binding_identifiers()
                    .iter()
                    .map(|id| id.name.as_str()),
            );
        }
    }

    fn function(
        &mut self,
        params: &FormalParameters<'a>,
        body: &FunctionBody<'a>,
        private: Option<&'a str>,
    ) {
        // A decorator runs in the enclosing environment. A default initializer
        // sees the parameters but cannot see declarations in the function body.
        for param in &params.items {
            self.visit_decorators(&param.decorators);
        }
        if let Some(rest) = &params.rest {
            self.visit_decorators(&rest.decorators);
        }
        self.frames.push(Frame::default());
        for param in &params.items {
            self.bind(&param.pattern);
        }
        if let Some(rest) = &params.rest {
            self.bind(&rest.rest.argument);
        }
        if let Some(scope) = self.frames.last_mut() {
            scope.locals.extend(private);
        }
        for param in &params.items {
            self.visit_binding_pattern(&param.pattern);
            if let Some(init) = &param.initializer {
                self.visit_expression(init);
            }
        }
        if let Some(rest) = &params.rest {
            self.visit_binding_pattern(&rest.rest.argument);
        }
        self.frames.push(Frame {
            var_scope: true,
            ..Frame::default()
        });
        self.visit_function_body(body);
        self.leave_scope();
        self.leave_scope();
    }
}

impl<'a> Visit<'a> for Scan<'a> {
    fn enter_scope(&mut self, flags: ScopeFlags, _: &Cell<Option<ScopeId>>) {
        self.frames.push(Frame {
            var_scope: flags.is_var(),
            ..Frame::default()
        });
    }

    fn leave_scope(&mut self) {
        if let Some(scope) = self.frames.pop() {
            if let Some(parent) = self.frames.last_mut() {
                // Resolve after walking all declarations, including those following the write.
                parent
                    .writes
                    .extend(scope.writes.difference(&scope.locals).copied());
            } else {
                self.module_writes = scope.writes;
            }
        }
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        // 'as', angle assertions, 'satisfies', '!' and nested parentheses are transparent.
        // A member assignment only mutates the object, it does not replace its binding.
        match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => self.write(id),
            _ => match target
                .get_expression()
                .map(Expression::get_inner_expression)
            {
                Some(Expression::Identifier(id)) => self.write(id),
                Some(expr) if !expr.is_member_expression() => self.unknown_target = true,
                _ => {}
            },
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        target: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.write(&target.binding);
        walk::walk_assignment_target_property_identifier(self, target);
    }

    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        if !declaration.declare {
            let var = declaration.kind.is_var();
            if let Some(scope) = self
                .frames
                .iter_mut()
                .rev()
                .find(|scope| !var || scope.var_scope)
            {
                for decl in &declaration.declarations {
                    for id in decl.id.get_binding_identifiers() {
                        scope.locals.insert(id.name.as_str());
                        // A module-level var may share the exported function's binding,
                        // including as the assignment target of a for-of/in declaration.
                        if var {
                            scope.writes.insert(id.name.as_str());
                        }
                    }
                }
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_function(&mut self, function: &Function<'a>, _: ScopeFlags) {
        if let Some(body) = &function.body {
            let name = function.id.as_ref().map(|id| id.name.as_str());
            if function.is_declaration()
                && let Some(scope) = self.frames.last_mut()
            {
                scope.locals.extend(name);
            }
            // A function declaration's body can replace its enclosing binding.
            // Only a named function expression has a private self binding.
            self.function(
                &function.params,
                body,
                name.filter(|_| function.is_expression()),
            );
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.function(&arrow.params, &arrow.body, None);
    }

    fn visit_catch_parameter(&mut self, param: &CatchParameter<'a>) {
        self.bind(&param.pattern);
        walk::walk_catch_parameter(self, param);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if class.is_declaration()
            && !class.declare
            && let Some(id) = &class.id
            && let Some(scope) = self.frames.last_mut()
        {
            scope.locals.insert(id.name.as_str());
        }
        // A class decorator is evaluated outside the class name environment.
        // The private name of a class expression binds its heritage and body.
        self.visit_decorators(&class.decorators);
        let mut class_scope = Frame::default();
        if let Some(id) = &class.id {
            class_scope.locals.insert(id.name.as_str());
        }
        self.frames.push(class_scope);
        if let Some(base) = &class.super_class {
            self.visit_expression(base);
        }
        self.visit_class_body(&class.body);
        self.leave_scope();
    }
}
