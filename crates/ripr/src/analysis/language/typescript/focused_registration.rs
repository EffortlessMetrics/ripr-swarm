//! #17986: a focused registration (`it.only`, `describe.only`) makes the
//! runner skip every unfocused test of the same file.
//!
//! Jest, Vitest, mocha, AVA and Playwright run only the focused tests of a
//! file that holds one, so an unfocused test there cannot notice a change.
//! `node:test` honours `only` just under `--test-only`, so a file that
//! imports it is left alone. Inside a focused suite the runners disagree on
//! whether a plain test beside a focused one runs (Vitest runs it, Jest and
//! mocha skip it), so every test under a focused suite keeps its reading.

use super::*;
use oxc_ast_visit::{Visit, walk};

/// The condition text an unfocused test of a focused file is indexed under.
pub(crate) const FOCUSED_ELSEWHERE: &str = "a `.only` registration elsewhere in this file";

/// Whether `call` registers through a `.only` member of a test or suite root
/// (`it.only(..)`, `describe.only(..)`, `test.only.each(..)(..)`,
/// `test.describe.only(..)`).
pub(crate) fn call_is_focused(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    let mut current = &call.callee;
    let mut focused = false;
    loop {
        match current {
            Expression::CallExpression(inner) => current = &inner.callee,
            Expression::TaggedTemplateExpression(tagged) => current = &tagged.tag,
            Expression::StaticMemberExpression(member) => {
                focused |= member.property.name == "only";
                current = &member.object;
            }
            Expression::Identifier(root) => {
                return focused
                    && matches!(
                        root.name.as_str(),
                        "test" | "it" | "specify" | "describe" | "context" | "suite"
                    );
            }
            _ => return false,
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
    struct Focus(bool);
    impl<'a> Visit<'a> for Focus {
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if call_is_focused(call) {
                self.0 = true;
            }
            if !self.0 {
                walk::walk_call_expression(self, call);
            }
        }
    }
    let mut focus = Focus(false);
    focus.visit_program(program);
    focus.0
}
