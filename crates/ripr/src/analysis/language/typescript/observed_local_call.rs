//! What a repair needs to know about the test statement it borrows (#22152,
//! #22166), read from the test's own source.
//!
//! `const r = area(2, 3); expect(r).toBe(1);` observes only `r`, so the finding
//! did not say which input the test uses, and the repair could repeat the
//! assertion the test already makes. [`observed_local_call`] states the call
//! behind the local. [`second_check`] states when a line added after the
//! assertion cannot help: it is returned, or the test counts its assertions.

use super::classifier::{observed_local_initializer, ts_mask_literals_and_comments};
use super::parse::parse_on_worker;
use super::{TypeScriptAssertion, TypeScriptOwner, TypeScriptTest, source_type_for};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, CallExpression, Expression, Function, ReturnStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};

/// `area(2, 3)`, or `await area(2, 3)`, when the asserted local holds exactly
/// that call of the owner, called by its own name, by an `alias` or as a
/// member of an object. Type arguments, casts and parentheses around the call
/// are left out. Anything else, such as `area(2, 3) + 1`, is `None`. So is any
/// local of a test that waits through a matcher (`expect(p).resolves`): the
/// local is then a promise, which `toBe` never equals.
pub(super) fn observed_local_call(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    aliases: &[String],
) -> Option<String> {
    if [".resolves", ".rejects"]
        .iter()
        .any(|wait| test.body_text.contains(wait))
    {
        return None;
    }
    let initializer = observed_local_initializer(test, assertion)?.text;
    // `parse_expression` rejects a top-level `await`.
    let wrapped = format!("async () => ({initializer}\n)");
    let mut names = aliases.to_vec();
    names.push(owner.name.clone());
    let member = owner.name.clone();
    parse_on_worker(&test.file, &wrapped, move |file, source, allocator| {
        let expression = parse_wrapped(file, source, allocator)?;
        let Expression::ArrowFunctionExpression(arrow) = &expression else {
            return None;
        };
        let (awaited, call) = whole_call(arrow.get_expression()?)?;
        let callee = match call.callee.get_inner_expression() {
            Expression::Identifier(id) if names.iter().any(|name| id.name.as_str() == name) => {
                id.span.source_text(source)
            }
            Expression::StaticMemberExpression(access)
                if !access.optional
                    && access.property.name.as_str() == member
                    && matches!(access.object, Expression::Identifier(_)) =>
            {
                access.span.source_text(source)
            }
            _ => return None,
        };
        let arguments = call
            .arguments
            .iter()
            .map(|argument| one_line(argument.span().source_text(source)))
            .collect::<Option<Vec<_>>>()?
            .join(", ");
        let wait = if awaited { "await " } else { "" };
        Some(format!("{wait}{callee}({arguments})"))
    })
    .ok()?
}

fn parse_wrapped<'a>(
    file: &std::path::Path,
    source: &'a str,
    allocator: &'a Allocator,
) -> Option<Expression<'a>> {
    let expression = Parser::new(allocator, source, source_type_for(file))
        .parse_expression()
        .ok()?;
    (expression.span().end as usize == source.len()).then_some(expression)
}

/// The call that is the whole value of `expression`, and whether the value is
/// awaited.
fn whole_call<'a, 'b>(expression: &'b Expression<'a>) -> Option<(bool, &'b CallExpression<'a>)> {
    match expression.get_inner_expression() {
        Expression::CallExpression(call) if !call.optional => Some((false, call)),
        Expression::AwaitExpression(wait) => match wait.argument.get_inner_expression() {
            Expression::CallExpression(call) if !call.optional => Some((true, call)),
            _ => None,
        },
        _ => None,
    }
}

/// `text` on one line. A line break inside a template or before a comment ends
/// means something, so such text is refused.
fn one_line(text: &str) -> Option<String> {
    if !text.contains(['\n', '\r']) {
        return Some(text.to_string());
    }
    (!text.contains(['`', '/', '\\']))
        .then(|| text.lines().map(str::trim).collect::<Vec<_>>().join(" "))
}

/// Why one more assertion after `assertion` cannot help its test: `returned`
/// when nothing runs after it (`return expect(area(2, 3)).toBe(1);`), `counted`
/// when the test states how many assertions it makes (`expect.assertions(1)`,
/// `t.plan(1)`). `expect.hasAssertions()` only asks for one.
pub(super) fn second_check(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    source: Option<&String>,
) -> Option<&'static str> {
    if counts_assertions(&test.body_text)
        || source.is_some_and(|source| each_test_counts_assertions(source))
    {
        return Some("counted");
    }
    let at = assertion.observed_start?;
    let source = source.filter(|_| test.body_text.contains("return"))?;
    parse_on_worker(&test.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        let mut finder = Returned {
            at,
            returned: false,
        };
        finder.visit_program(&parsed.program);
        finder.returned
    })
    .is_ok_and(|returned| returned)
    .then_some("returned")
}

/// The code of `text` without literals, comments and white space.
fn compact_code(text: &str) -> String {
    ts_mask_literals_and_comments(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// `beforeEach(() => { expect.assertions(1); })`, for any test of the file.
fn each_test_counts_assertions(source: &str) -> bool {
    if !source.contains("beforeEach") || !source.contains("assertions") {
        return false;
    }
    let code = compact_code(source);
    code.match_indices("beforeEach(").any(|(at, _)| {
        let mut depth = 0i32;
        let end = code[at..].find(|c: char| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            c == ')' && depth == 0
        });
        end.is_some_and(|end| code[at..at + end].contains("expect.assertions("))
    })
}

fn counts_assertions(body: &str) -> bool {
    if !body.contains("assertions") && !body.contains("plan") {
        return false;
    }
    let code = compact_code(body);
    code.contains("expect.assertions(")
        || ["t", "tc", "ctx", "context"].iter().any(|context| {
            // An object of the test's own is not the runner's context.
            if ["const", "let", "var"]
                .iter()
                .any(|keyword| code.contains(&format!("{keyword}{context}=")))
            {
                return false;
            }
            code.match_indices(&format!("{context}.plan("))
                .any(|(at, _)| {
                    !code[..at]
                        .ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
                })
        })
}

/// Whether the innermost statement list around `at` ends with a `return` that
/// holds it. A block inside the returned value has room for one more line.
struct Returned {
    at: u32,
    returned: bool,
}

impl Returned {
    fn holds(&self, span: Span) -> bool {
        span.start <= self.at && self.at < span.end
    }
}

impl<'a> Visit<'a> for Returned {
    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if self.holds(statement.span) {
            self.returned = true;
            walk::walk_return_statement(self, statement);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        if self.holds(function.span) {
            self.returned = false;
            walk::walk_function(self, function, flags);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if self.holds(arrow.span) {
            self.returned &= arrow.expression;
            walk::walk_arrow_function_expression(self, arrow);
        }
    }
}
