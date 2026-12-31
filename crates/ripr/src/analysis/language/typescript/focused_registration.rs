//! #17986: a focused registration (`it.only`, `describe.only`, Jest's `fit`
//! and `fdescribe`, Vitest's `{ only: true }`) makes the runner skip every
//! unfocused test of the same file.
//!
//! Jest, Vitest, mocha, AVA and Playwright run only the focused tests of a
//! file that holds one, so an unfocused test there cannot notice a change.
//! `node:test` honours `only` just under `--test-only`, so a file that
//! imports it is left alone. Inside a focused suite the runners disagree on
//! whether a plain test beside a focused one runs (Vitest runs it, Jest and
//! mocha skip it), so every test under a focused suite keeps its reading.
//! `fit` and `fdescribe` are globals: a file that binds the name itself is
//! left alone.

use super::*;
use oxc_ast_visit::{Visit, walk};

/// How a file's focus is written, as the condition text its unfocused tests
/// are indexed under.
pub(crate) const FOCUSED_ELSEWHERE: &str = "a `.only` registration elsewhere in this file";
const FIT_ELSEWHERE: &str = "a `fit` or `fdescribe` registration elsewhere in this file";
const ONLY_OPTION_ELSEWHERE: &str = "an `only: true` registration elsewhere in this file";

/// The words that name the focus an indexed condition stands for.
pub(crate) fn focus_named_by(condition: &str) -> Option<&'static str> {
    [
        (FOCUSED_ELSEWHERE, "`.only`"),
        (FIT_ELSEWHERE, "`fit` or `fdescribe`"),
        (ONLY_OPTION_ELSEWHERE, "`only: true`"),
    ]
    .into_iter()
    .find_map(|(text, name)| condition.contains(text).then_some(name))
}

/// The focus `call` registers with, if any: a `.only` member of a test or
/// suite root (`it.only(..)`, `describe.only(..)`, `test.only.each(..)(..)`,
/// `test.describe.only(..)`), `fit(..)` / `fdescribe(..)`, or an options
/// object with `only: true`.
fn focus_of(call: &oxc_ast::ast::CallExpression<'_>) -> Option<&'static str> {
    let mut current = &call.callee;
    let mut only = false;
    loop {
        match current {
            Expression::CallExpression(inner) => current = &inner.callee,
            Expression::TaggedTemplateExpression(tagged) => current = &tagged.tag,
            Expression::StaticMemberExpression(member) => {
                only |= member.property.name == "only";
                current = &member.object;
            }
            Expression::Identifier(root) => {
                return match root.name.as_str() {
                    // A registration has a title and a body.
                    "fit" | "fdescribe" if call.arguments.len() >= 2 => Some(FIT_ELSEWHERE),
                    "test" | "it" | "specify" | "describe" | "context" | "suite" if only => {
                        Some(FOCUSED_ELSEWHERE)
                    }
                    "test" | "it" | "describe" | "suite" if has_only_option(call) => {
                        Some(ONLY_OPTION_ELSEWHERE)
                    }
                    _ => None,
                };
            }
            _ => return None,
        }
    }
}

/// `it('title', { only: true }, fn)`.
fn has_only_option(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    let Some(Argument::ObjectExpression(options)) = call.arguments.get(1) else {
        return false;
    };
    call.arguments.len() >= 3
        && options.properties.iter().any(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed
                    && property.key.static_name().as_deref() == Some("only")
                    && matches!(&property.value, Expression::BooleanLiteral(value) if value.value))
        })
}

/// Whether `call` itself is a focused registration.
pub(crate) fn call_is_focused(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    focus_of(call).is_some()
}

/// The condition text for the file's unfocused tests, when it holds a
/// focused registration that its runner honours without a flag.
pub(crate) fn file_focus(
    program: &oxc_ast::ast::Program<'_>,
    imports: &[TypeScriptImport],
) -> Option<&'static str> {
    let loads = |source: &str| imports.iter().any(|import| import.source == source);
    if loads("node:test") || loads("test") {
        return None;
    }
    #[derive(Default)]
    struct Focus {
        found: Vec<&'static str>,
        binds_fit: bool,
    }
    impl<'a> Visit<'a> for Focus {
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            self.found.extend(focus_of(call));
            walk::walk_call_expression(self, call);
        }
        fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.binds_fit |= matches!(id.name.as_str(), "fit" | "fdescribe");
        }
    }
    let mut focus = Focus::default();
    focus.visit_program(program);
    focus.found.into_iter().find(|found| match *found {
        FIT_ELSEWHERE => !focus.binds_fit,
        // Only Vitest reads the options object; Jest and mocha do not.
        ONLY_OPTION_ELSEWHERE => loads("vitest"),
        _ => true,
    })
}
