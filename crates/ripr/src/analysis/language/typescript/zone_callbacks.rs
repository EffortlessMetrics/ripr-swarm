//! Angular's test callbacks inside `fakeAsync(..)` and `waitForAsync(..)`
//! (#22426).
//!
//! ```ts
//! it('charges', fakeAsync(() => { expect(users.fee(100)).toBe(10); }));
//! ```
//!
//! The wrapper runs the function as the test's body and fails when it throws,
//! but the readers of a test expect the function itself. Like the table forms,
//! this rewrites the file's source to the plain registration and lets the
//! unchanged extractor run on it: the wrapper becomes spaces, so no line and
//! no offset moves.
//!
//! Left as written:
//!
//! - a wrapper that is not the import of `@angular/core/testing`, or whose name
//!   the file binds again;
//! - a wrapper with options, or around anything but a function written there
//!   (`fakeAsync(inject([Users], (users) => ..))`);
//! - an `async` function in `fakeAsync`: what follows an `await` may never run
//!   there, and the test still passes;
//! - a function with a parameter. `waitForAsync` hands it none, and `fakeAsync`
//!   only the row of an `it.each` table.

use super::table_forms::Rewritten;
use oxc_ast::ast::{
    Argument, BindingIdentifier, CallExpression, Expression, ImportDeclaration,
    ImportDeclarationSpecifier, Program,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use std::collections::HashMap;

const PACKAGE: &str = "@angular/core/testing";

/// Functions that run their second argument as a test.
const TESTS: &[&str] = &["it", "test", "fit", "xit", "xtest"];

/// Functions that run their first argument around tests.
const HOOKS: &[&str] = &["beforeEach", "beforeAll", "afterEach", "afterAll"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrapper {
    FakeAsync,
    /// `waitForAsync`, or `async`, its name before Angular 11.
    WaitForAsync,
}

/// Whether the file may hold a wrapped callback, or checks through the context
/// its runner hands to a test (#23429).
pub(crate) fn may_wrap_callbacks(source: &str) -> bool {
    source.contains(PACKAGE) || super::context_expect::may_expect_through_context(source)
}

/// The source with every readable wrapped callback in its plain form. A file
/// without Angular's wrappers has its context checks rewritten instead.
pub(crate) fn unwrapped_callbacks(program: &Program<'_>, source: &str) -> Option<Rewritten> {
    if !source.contains(PACKAGE) {
        return super::context_expect::plain_context_expects(program, source);
    }
    let mut names = Names::default();
    names.visit_program(program);
    let bound = names.bound;
    names
        .wrappers
        .retain(|(name, _)| bound.get(name) == Some(&1));
    if names.wrappers.is_empty() {
        return None;
    }
    let mut callbacks = Callbacks {
        wrappers: names.wrappers,
        blank: Vec::new(),
    };
    callbacks.visit_program(program);
    if callbacks.blank.is_empty() {
        return None;
    }
    let mut text = String::with_capacity(source.len());
    let mut at = 0;
    for span in callbacks.blank {
        let (start, end) = (span.start as usize, span.end as usize);
        text.push_str(source.get(at..start)?);
        for byte in source.get(start..end)?.bytes() {
            text.push(if matches!(byte, b'\n' | b'\r') {
                char::from(byte)
            } else {
                ' '
            });
        }
        at = end;
    }
    text.push_str(source.get(at..)?);
    Some(Rewritten::in_place(text))
}

/// The wrappers a file imports, and how often it binds each name.
#[derive(Default)]
struct Names {
    wrappers: Vec<(String, Wrapper)>,
    bound: HashMap<String, usize>,
}

impl<'a> Visit<'a> for Names {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if import.source.value == PACKAGE {
            for specifier in import.specifiers.iter().flatten() {
                let ImportDeclarationSpecifier::ImportSpecifier(named) = specifier else {
                    continue;
                };
                let wrapper = match named.imported.name().as_str() {
                    "fakeAsync" => Wrapper::FakeAsync,
                    "waitForAsync" | "async" => Wrapper::WaitForAsync,
                    _ => continue,
                };
                self.wrappers.push((named.local.name.to_string(), wrapper));
            }
        }
        walk::walk_import_declaration(self, import);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.bound.entry(name.name.to_string()).or_default() += 1;
    }
}

struct Callbacks {
    wrappers: Vec<(String, Wrapper)>,
    /// What stands around each callback, in source order.
    blank: Vec<Span>,
}

impl Callbacks {
    /// The function `argument` runs, when it is one of the wrappers around it.
    fn wrapped(&self, argument: &Argument<'_>, table: bool) -> Option<(Span, Span)> {
        let Argument::CallExpression(call) = argument else {
            return None;
        };
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        let (_, wrapper) = self
            .wrappers
            .iter()
            .find(|(name, _)| name == callee.name.as_str())?;
        let [function] = call.arguments.as_slice() else {
            return None;
        };
        let (asynchronous, params) = match function {
            Argument::ArrowFunctionExpression(arrow) => (arrow.r#async, &arrow.params),
            Argument::FunctionExpression(function) if !function.generator => {
                (function.r#async, &function.params)
            }
            _ => return None,
        };
        let takes_row = table && *wrapper == Wrapper::FakeAsync;
        let has_params = !params.items.is_empty() || params.rest.is_some();
        (!call.optional
            && !(asynchronous && *wrapper == Wrapper::FakeAsync)
            && (takes_row || !has_params))
            .then(|| (call.span, function.span()))
    }
}

impl<'a> Visit<'a> for Callbacks {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let root = registration_root(&call.callee).unwrap_or_default();
        let argument = if TESTS.contains(&root) {
            call.arguments.get(1)
        } else if HOOKS.contains(&root) {
            call.arguments.first()
        } else {
            None
        };
        if let Some(argument) = argument {
            let table = matches!(
                &call.callee,
                Expression::CallExpression(_) | Expression::TaggedTemplateExpression(_)
            );
            if let Some((outer, inner)) = self.wrapped(argument, table) {
                self.blank.push(Span::new(outer.start, inner.start));
                self.blank.push(Span::new(inner.end, outer.end));
                return;
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// `it` of `it.only(..)`, `it.each([..])(..)`.
fn registration_root<'a>(callee: &Expression<'a>) -> Option<&'a str> {
    match callee {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::StaticMemberExpression(member) => registration_root(&member.object),
        Expression::CallExpression(call) => registration_root(&call.callee),
        Expression::TaggedTemplateExpression(tagged) => registration_root(&tagged.tag),
        _ => None,
    }
}
