//! Setup that may skip a test or change its rows in a way no reading follows.

use super::*;
use oxc_ast_visit::walk;

/// Whether a hook of `program` gets something from the runner:
/// `beforeEach((context) => context["sk" + "ip"]())`,
/// `beforeEach(function () { arguments[0].n = 3; })`.
pub(super) fn a_hook_is_handed_something(program: &Program<'_>) -> bool {
    let mut hooks = Hooks::default();
    hooks.visit_program(program);
    hooks.is_handed
}

#[derive(Default)]
struct Hooks {
    is_handed: bool,
}

impl<'a> Visit<'a> for Hooks {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let name = match &call.callee {
            Expression::Identifier(name) => name.name.as_str(),
            callee => callee
                .as_member_expression()
                .and_then(MemberExpression::static_property_name)
                .unwrap_or_default(),
        };
        if ["before", "after", "around"]
            .iter()
            .any(|when| name.starts_with(when))
        {
            self.is_handed |= match call.arguments.first() {
                Some(Argument::ArrowFunctionExpression(hook)) => has_parameters(&hook.params),
                Some(Argument::FunctionExpression(hook)) => has_parameters(&hook.params),
                _ => false,
            };
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.is_handed |= name.name == "arguments";
    }
}

fn has_parameters(parameters: &FormalParameters<'_>) -> bool {
    !parameters.items.is_empty() || parameters.rest.is_some()
}
