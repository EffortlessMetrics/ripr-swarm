//! How a registered test's own callback can take a pasted assertion that
//! waits for a promise (#20219).
//!
//! A rejection suggestion is pasted into the related test, so the callback
//! that test hands to its runner decides which spellings are valid there. A
//! callback nested in it (`.then`, `waitFor`) does not.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, CallExpression, Expression, FormalParameters, FunctionBody, IdentifierReference,
    Statement, StaticMemberExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// `None` for an `async` callback, where `await` is valid and the related
/// assertion's own form stands. Otherwise the `typescript_repair_rejection_wait`
/// value: `expression` for an arrow without braces, `return` for a block body,
/// and `unavailable` for a `done` callback (a runner refuses a returned promise
/// there) or a callback that cannot be read.
pub(super) fn sync_callback_rejection_wait(registration: &str) -> Option<&'static str> {
    for source_type in [SourceType::ts(), SourceType::tsx()] {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, registration, source_type).parse();
        if !parsed.errors.is_empty() {
            continue;
        }
        let Some(Statement::ExpressionStatement(statement)) = parsed.program.body.first() else {
            break;
        };
        let Expression::CallExpression(call) = &statement.expression else {
            break;
        };
        // `test.each(table)(..)`, ``test.each`..`(..)`` and `test.for(rows)(..)`
        // hand the callback row values, which it may pass on freely.
        let rows = matches!(
            call.callee,
            Expression::CallExpression(_) | Expression::TaggedTemplateExpression(_)
        );
        if let Some(wait) = inline_callback_wait(call, rows) {
            return wait;
        }
        // A `test(title, name)` registration: the named function follows.
        return match parsed.program.body.get(1) {
            Some(Statement::FunctionDeclaration(function)) if !function.generator => {
                match &function.body {
                    Some(_) if function.r#async => None,
                    Some(body) if !takes_done(&function.params, body, rows) => Some("return"),
                    _ => Some("unavailable"),
                }
            }
            _ => Some("unavailable"),
        };
    }
    Some("unavailable")
}

/// The answer for the last function written among the registration's
/// arguments, or `None` when none is written there.
fn inline_callback_wait(call: &CallExpression<'_>, rows: bool) -> Option<Option<&'static str>> {
    call.arguments
        .iter()
        .rev()
        .find_map(|argument| match argument {
            Argument::ArrowFunctionExpression(arrow) => Some(if arrow.r#async {
                None
            } else if takes_done(&arrow.params, &arrow.body, rows) {
                Some("unavailable")
            } else if arrow.expression {
                Some("expression")
            } else {
                Some("return")
            }),
            Argument::FunctionExpression(function) => Some(match &function.body {
                _ if function.r#async => None,
                Some(body) if !function.generator && !takes_done(&function.params, body, rows) => {
                    Some("return")
                }
                _ => Some("unavailable"),
            }),
            _ => None,
        })
}

/// Whether a parameter is a `done` callback: named `done`, called, or (outside
/// a row table) handed on as a value. A context parameter (`t.is(..)`,
/// `ctx.expect(..)`) is only read through its members.
fn takes_done(params: &FormalParameters<'_>, body: &FunctionBody<'_>, rows: bool) -> bool {
    params.items.iter().any(|parameter| {
        let Some(name) = parameter.pattern.get_identifier_name() else {
            return false;
        };
        let mut uses = ParameterUses {
            name: name.as_str(),
            called: false,
            handed_on: false,
        };
        uses.visit_function_body(body);
        uses.name == "done" || uses.called || (!rows && uses.handed_on)
    })
}

struct ParameterUses<'n> {
    name: &'n str,
    called: bool,
    handed_on: bool,
}

impl ParameterUses<'_> {
    fn names(&self, expression: &Expression<'_>) -> bool {
        matches!(expression, Expression::Identifier(ident) if ident.name == self.name)
    }
}

impl<'a> Visit<'a> for ParameterUses<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.called |= self.names(&call.callee);
        walk::walk_call_expression(self, call);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if !self.names(&member.object) {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
        self.handed_on |= ident.name == self.name;
    }
}

#[cfg(test)]
mod tests {
    use super::sync_callback_rejection_wait;

    #[test]
    fn the_registered_callback_decides_how_a_pasted_rejection_can_wait() {
        for (registration, expected) in [
            ("test('t', async () => { run(); })", None),
            ("it('t', async function () {}, 1000)", None),
            ("test('t', () => { run(); })", Some("return")),
            ("test('t', function () { run(); })", Some("return")),
            ("test('t', () => run())", Some("expression")),
            ("test('t', (t) => { t.is(run(), 1); })", Some("return")),
            (
                "test('t', ({ expect }) => { expect(run()); })",
                Some("return"),
            ),
            (
                "test.each(['a'])('t', (v) => { expect(run(v)); })",
                Some("return"),
            ),
            (
                "test('t', (done) => { run(); done(); })",
                Some("unavailable"),
            ),
            ("test('t', (finish) => run(finish))", Some("unavailable")),
            (
                "test.each([[1]])('t', (v, cb) => { cb(); })",
                Some("unavailable"),
            ),
            ("test('t', check)\nfunction check() {}", Some("return")),
            ("test('t', check)\nasync function check() {}", None),
            ("test('t', check)", Some("unavailable")),
        ] {
            assert_eq!(
                sync_callback_rejection_wait(registration),
                expected,
                "{registration}"
            );
        }
    }
}
