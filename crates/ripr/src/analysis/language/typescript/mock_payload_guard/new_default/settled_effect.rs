//! Whether a mounted component makes the changed call again only when the
//! value in front of the default changes (RIPR-SPEC-0247 rule 7).
//!
//! ```tsx
//! const [devtools] = React.useState(() => new Devtools());
//! React.useEffect(() => {
//!   devtools.setPosition(position || 'bottom');
//! }, [position, devtools]);
//! ```
//!
//! A component that an earlier test left mounted renders again when its state
//! or a store changes. This effect does not run again with it: the instance
//! never changes, and the value is a prop of the element.

use super::absent_value::member_path;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// Whether the one `.method(path ..)` of a component's `body` stands directly
/// in such an effect. The caller has checked that the hook that lists the
/// instance is React's own.
pub(super) fn runs_again_only_for(path: &[String], body: &FunctionBody<'_>, method: &str) -> bool {
    let mut waits = Waits::default();
    waits.visit_function_body(body);
    !waits.found
        && body.statements.iter().any(|statement| {
            let Statement::ExpressionStatement(statement) = statement else {
                return false;
            };
            let Expression::CallExpression(call) = &statement.expression else {
                return false;
            };
            let [
                Argument::ArrowFunctionExpression(effect),
                Argument::ArrayExpression(list),
            ] = call.arguments.as_slice()
            else {
                return false;
            };
            let mut direct = DirectCall {
                method,
                receiver: None,
            };
            direct.visit_function_body(&effect.body);
            let Some(receiver) = direct.receiver else {
                return false;
            };
            let listed: Option<Vec<Vec<String>>> = list
                .elements
                .iter()
                .map(|item| item.as_expression().and_then(member_path))
                .collect();
            let instance = vec![receiver.clone()];
            !effect.r#async
                && ["useEffect", "useLayoutEffect"].contains(&called_name(call))
                && listed.is_some_and(|listed| {
                    listed.contains(&instance)
                        && listed.iter().any(|item| item == path)
                        && listed.iter().all(|item| *item == instance || item == path)
                })
                && is_kept_state(body, &receiver)
        })
}

/// `const [receiver] = useState(..)`: nothing can put another value there.
fn is_kept_state(body: &FunctionBody<'_>, receiver: &str) -> bool {
    body.statements.iter().any(|statement| {
        let Statement::VariableDeclaration(variables) = statement else {
            return false;
        };
        variables.declarations.iter().any(|one| {
            let (BindingPattern::ArrayPattern(names), Some(Expression::CallExpression(call))) =
                (&one.id, &one.init)
            else {
                return false;
            };
            names.rest.is_none()
                && matches!(
                    names.elements.as_slice(),
                    [Some(BindingPattern::BindingIdentifier(id))] if id.name == receiver
                )
                && called_name(call) == "useState"
        })
    })
}

/// `useState` of `useState(..)` and `React.useState(..)`.
fn called_name<'e>(call: &'e CallExpression<'_>) -> &'e str {
    match call.callee.get_inner_expression() {
        Expression::Identifier(id) => id.name.as_str(),
        Expression::StaticMemberExpression(member) => member.property.name.as_str(),
        _ => "",
    }
}

/// Finds the object of `.method(..)` outside any further function, which a
/// timer or a listener could run in a later test.
struct DirectCall<'s> {
    method: &'s str,
    receiver: Option<String>,
}

impl<'a> Visit<'a> for DirectCall<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
            && member.property.name == self.method
            && let Expression::Identifier(receiver) = member.object.get_inner_expression()
        {
            self.receiver = Some(receiver.name.to_string());
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
}

/// A component that waits for data mounts, and runs its effects, when the data
/// arrives. That can be during a later test.
#[derive(Default)]
struct Waits {
    found: bool,
}

impl<'a> Visit<'a> for Waits {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let name = called_name(call);
        self.found |= name == "use" || name.contains("Suspense") || name.contains("suspense");
        walk::walk_call_expression(self, call);
    }

    fn visit_throw_statement(&mut self, _: &ThrowStatement<'a>) {
        self.found = true;
    }
}
