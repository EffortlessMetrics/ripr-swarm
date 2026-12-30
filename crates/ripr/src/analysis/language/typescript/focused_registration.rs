//! #17986: a focused registration (`it.only`, `describe.only`) makes the
//! runner skip every unfocused test of the same file.
//!
//! Jest, Vitest, mocha, AVA and Playwright run only the focused tests of a
//! file that holds one, so an unfocused test there cannot notice a change.
//! `node:test` honours `only` just under `--test-only`, so a file that
//! imports it is left alone. Inside a focused suite the runners disagree on
//! whether a plain test beside a focused one runs (Vitest runs it, Jest and
//! mocha skip it), so every test under a focused suite keeps its reading.

use super::tests_extract::TEST_RUNNER_MODULES;
use super::*;
use oxc_ast::ast::{BindingIdentifier, BindingPattern, IdentifierReference, ObjectPropertyKind};
use oxc_ast_visit::{Visit, walk};
use std::collections::HashSet;

/// The condition text an unfocused test of a focused file is indexed under.
pub(crate) const FOCUSED_ELSEWHERE: &str = "a `.only` registration elsewhere in this file";

/// The names a runner registers tests and suites through.
const ROOTS: [&str; 6] = ["test", "it", "specify", "describe", "context", "suite"];

/// Jest and Jasmine globals that register a focused test or suite.
const FOCUS_GLOBALS: [&str; 2] = ["fit", "fdescribe"];

/// `object.member`, also spelled `object["member"]`.
fn member<'e, 'a>(expression: &'e Expression<'a>) -> Option<(&'e Expression<'a>, &'e str)> {
    match expression {
        Expression::StaticMemberExpression(member) => {
            Some((&member.object, member.property.name.as_str()))
        }
        Expression::ComputedMemberExpression(member) => {
            let key = match &member.expression {
                Expression::StringLiteral(key) => key.value.as_str(),
                Expression::TemplateLiteral(key) if key.expressions.is_empty() => {
                    key.quasis.first()?.value.cooked.as_ref()?.as_str()
                }
                _ => return None,
            };
            Some((&member.object, key))
        }
        _ => None,
    }
}

/// The name a member and call chain starts from, and whether the chain reads
/// `only` on the way.
fn chain<'e>(mut current: &'e Expression<'_>) -> Option<(&'e str, bool)> {
    let mut only = false;
    loop {
        current = current.get_inner_expression();
        match current {
            Expression::CallExpression(inner) => current = &inner.callee,
            Expression::TaggedTemplateExpression(tagged) => current = &tagged.tag,
            Expression::SequenceExpression(sequence) => current = sequence.expressions.last()?,
            Expression::Identifier(root) => return Some((root.name.as_str(), only)),
            Expression::ComputedMemberExpression(computed) => {
                only |= member(current).is_some_and(|(_, name)| name == "only");
                current = &computed.object;
            }
            _ => {
                let (object, name) = member(current)?;
                only |= name == "only";
                current = object;
            }
        }
    }
}

/// Whether `object` has an `only` key: written `true` when `literal`, else
/// with any value but `false`. A spread of a local in `focusing` counts too.
fn focusing_options(
    object: &oxc_ast::ast::ObjectExpression<'_>,
    literal: bool,
    focusing: &HashSet<String>,
) -> bool {
    object.properties.iter().any(|property| match property {
        ObjectPropertyKind::ObjectProperty(property) => {
            property.key.static_name().is_some_and(|key| key == "only")
                && match property.value.get_inner_expression() {
                    Expression::BooleanLiteral(value) => value.value,
                    _ => !literal,
                }
        }
        ObjectPropertyKind::SpreadProperty(spread) => {
            !literal
                && matches!(&spread.argument, Expression::Identifier(id)
                    if focusing.contains(id.name.as_str()))
        }
    })
}

/// Whether this registration is itself focused, so its own runner runs it:
/// an `only` member, `fit` / `fdescribe`, or a literal `{ only: true }`
/// option.
pub(crate) fn call_is_focused(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    let Some((root, only)) = chain(&call.callee) else {
        return false;
    };
    only || FOCUS_GLOBALS.contains(&root)
        || call.arguments.iter().any(|argument| {
            matches!(argument, Argument::ObjectExpression(object)
                if focusing_options(object, true, &HashSet::new()))
        })
}

/// What a file says about focus. Over-reading only withholds credit from the
/// file's unfocused tests.
#[derive(Default)]
struct Focus {
    /// Names bound to a runner's test or suite functions.
    runners: HashSet<String>,
    /// Locals holding options with an `only` key.
    options: HashSet<String>,
    /// `fit` / `fdescribe` the file declares or imports as something else.
    own: HashSet<String>,
    /// References to `fit` / `fdescribe`.
    globals: HashSet<String>,
    focused: bool,
}

impl Focus {
    fn is_runner(&self, name: &str) -> bool {
        ROOTS.contains(&name) || self.runners.contains(name)
    }
}

impl<'a> Visit<'a> for Focus {
    fn visit_variable_declarator(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            let from_runner = chain(init).is_some_and(|(root, _)| self.is_runner(root));
            match &declarator.id {
                BindingPattern::BindingIdentifier(local) => {
                    if from_runner {
                        self.runners.insert(local.name.to_string());
                    }
                    if let Expression::ObjectExpression(object) = init.get_inner_expression()
                        && focusing_options(object, false, &self.options)
                    {
                        self.options.insert(local.name.to_string());
                    }
                }
                BindingPattern::ObjectPattern(pattern) if from_runner => {
                    for property in &pattern.properties {
                        let Some(key) = property.key.static_name() else {
                            continue;
                        };
                        self.focused |= key == "only";
                        if ROOTS.contains(&key.as_ref()) {
                            for local in property.value.get_binding_identifiers() {
                                self.runners.insert(local.name.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    // `test.only` read anywhere: called, or kept to be called later.
    fn visit_member_expression(&mut self, expression: &oxc_ast::ast::MemberExpression<'a>) {
        let (object, name) = match expression {
            oxc_ast::ast::MemberExpression::StaticMemberExpression(member) => {
                (&member.object, member.property.name.as_str())
            }
            oxc_ast::ast::MemberExpression::ComputedMemberExpression(member) => {
                match &member.expression {
                    Expression::StringLiteral(key) => (&member.object, key.value.as_str()),
                    Expression::TemplateLiteral(key) if key.expressions.is_empty() => (
                        &member.object,
                        key.quasis
                            .first()
                            .and_then(|quasi| quasi.value.cooked.as_ref())
                            .map_or("", |cooked| cooked.as_str()),
                    ),
                    _ => (&member.object, ""),
                }
            }
            oxc_ast::ast::MemberExpression::PrivateFieldExpression(member) => (&member.object, ""),
        };
        self.focused |=
            name == "only" && chain(object).is_some_and(|(root, _)| self.is_runner(root));
        self.focused |= FOCUS_GLOBALS.contains(&name)
            && matches!(object, Expression::Identifier(id) if id.name == "globalThis");
        walk::walk_member_expression(self, expression);
    }

    // `opts.only = true`.
    fn visit_assignment_expression(&mut self, assignment: &oxc_ast::ast::AssignmentExpression<'a>) {
        if let oxc_ast::ast::AssignmentTarget::StaticMemberExpression(target) = &assignment.left
            && target.property.name == "only"
            && let Expression::Identifier(object) = &target.object
        {
            self.options.insert(object.name.to_string());
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if let Some((root, only)) = chain(&call.callee) {
            // A test or suite registration: a title and a callback.
            let registers = matches!(
                call.arguments.first(),
                Some(Argument::StringLiteral(_) | Argument::TemplateLiteral(_))
            ) && call.arguments.iter().any(|argument| {
                matches!(
                    argument,
                    Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
                )
            });
            // `myTest.only("..", fn)` on an imported or extended test.
            self.focused |= only && registers;
            if (registers || self.is_runner(root)) && call.arguments.len() > 1 {
                self.focused |= call.arguments.iter().any(|argument| match argument {
                    Argument::ObjectExpression(object) => {
                        focusing_options(object, false, &self.options)
                    }
                    Argument::Identifier(id) => self.options.contains(id.name.as_str()),
                    _ => false,
                });
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        if FOCUS_GLOBALS.contains(&identifier.name.as_str()) {
            self.globals.insert(identifier.name.to_string());
        }
    }

    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        if FOCUS_GLOBALS.contains(&identifier.name.as_str()) {
            self.own.insert(identifier.name.to_string());
        }
    }
}

/// Whether the file holds a focused registration that its runner honours
/// without a flag.
pub(crate) fn file_has_focused_registration(
    program: &oxc_ast::ast::Program<'_>,
    imports: &[TypeScriptImport],
) -> bool {
    if imports
        .iter()
        .any(|import| matches!(import.source.as_str(), "node:test" | "test"))
    {
        return false;
    }
    let mut focus = Focus::default();
    for import in imports {
        if TEST_RUNNER_MODULES.contains(&import.source.as_str())
            && (import.namespace
                || import
                    .imported
                    .as_deref()
                    .is_some_and(|name| ROOTS.contains(&name)))
        {
            focus.runners.insert(import.local.clone());
        }
    }
    focus.visit_program(program);
    // Jest exports its focus globals too.
    for import in imports {
        if import.source == "@jest/globals" {
            focus.own.remove(&import.local);
        }
    }
    focus.focused || focus.globals.difference(&focus.own).next().is_some()
}
