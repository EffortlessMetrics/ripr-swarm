//! Checks of an object that changes which no reading reached (#21640).
//!
//! `afterEach(() => { expect(box.items).toEqual([5]) })` and a check in a local
//! function do not name the member that changed `box`, and ripr extracts no
//! assertion from them.

use super::*;
use oxc_ast_visit::walk;
use oxc_span::Span;

struct Checks<'n> {
    member: &'n str,
    /// The callbacks of the tests, and those of the hooks after them.
    tests: Vec<Span>,
    after: Vec<Span>,
    checks: Vec<u32>,
    /// `verify(box)`: a function that may check what it gets.
    handed: Vec<u32>,
    /// `verify()`: one that may check what is around it.
    called: Vec<u32>,
    /// Where the member is named.
    named: Vec<u32>,
}

/// Whether a check in `program` stands outside `ran`, the parts that were read,
/// and may see what `member` did.
pub(super) fn may_miss_a_check(program: &Program<'_>, ran: &[Range<u32>], member: &str) -> bool {
    let mut found = Checks {
        member,
        tests: Vec::new(),
        after: Vec::new(),
        checks: Vec::new(),
        handed: Vec::new(),
        called: Vec::new(),
        named: Vec::new(),
    };
    found.visit_program(program);
    let inside = |spans: &[Span], at: u32| {
        spans
            .iter()
            .find(|span| (span.start..span.end).contains(&at))
            .copied()
    };
    let named_around_the_tests = found
        .named
        .iter()
        .any(|at| inside(&found.tests, *at).is_none());
    // A test that names the member nowhere runs it only through a hook.
    let runs_member = |test: Span| {
        named_around_the_tests
            || found
                .named
                .iter()
                .any(|at| (test.start..test.end).contains(at))
    };
    let unread = |at: &&u32| !ran.iter().any(|part| part.contains(at));
    let in_a_test = |at: &u32| inside(&found.tests, *at).map(runs_member);
    found
        .checks
        .iter()
        .filter(unread)
        .any(|at| in_a_test(at).unwrap_or(true))
        || found
            .handed
            .iter()
            .filter(unread)
            .any(|at| in_a_test(at).unwrap_or(inside(&found.after, *at).is_some()))
        || found
            .called
            .iter()
            .filter(unread)
            .any(|at| in_a_test(at) == Some(true))
}

impl<'a> Visit<'a> for Checks<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let at = call.span.start;
        let callee = unwrapped(&call.callee);
        let root = match callee.as_member_expression() {
            Some(member) => unwrapped(member.object()),
            None => callee,
        };
        let is_member = callee.as_member_expression().is_some();
        if let Expression::Identifier(name) = root {
            match name.name.as_str() {
                "assert" => self.checks.push(at),
                "expect" => {
                    let kind = callee
                        .as_member_expression()
                        .and_then(MemberExpression::static_property_name);
                    if !is_member || matches!(kind, Some("soft" | "poll")) {
                        self.checks.push(at);
                    }
                }
                "it" | "test" | "specify" | "describe" | "suite" | "context" | "done" => {}
                "afterEach" | "afterAll" | "after" => {
                    self.after.extend(call.arguments.iter().map(GetSpan::span));
                }
                _ if is_member => {}
                _ if call.arguments.is_empty() => self.called.push(at),
                _ => self.handed.push(at),
            }
        }
        if test_scope::is_test(callee) {
            let callbacks = call.arguments.iter().filter(|given| {
                matches!(
                    given,
                    Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
                )
            });
            self.tests.extend(callbacks.map(GetSpan::span));
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_name(&mut self, name: &IdentifierName<'a>) {
        if name.name == self.member {
            self.named.push(name.span.start);
        }
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        if name.name == self.member {
            self.named.push(name.span.start);
        }
    }

    // `let box: Box` runs nothing.
    fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}
}
