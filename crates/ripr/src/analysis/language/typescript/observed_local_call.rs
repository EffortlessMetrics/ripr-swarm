//! What a repair needs to know about the test statement it borrows (#22152,
//! #22166), read from the test's own source.
//!
//! `const r = area(2, 3); expect(r).toBe(1);` observes only `r`, so the finding
//! did not say which input the test uses, and the repair could repeat the
//! assertion the test already makes. [`observed_local_call`] states the call
//! behind the local. [`second_checks`] states when a line added after the
//! assertion cannot help: it is returned, or the test counts its assertions.

use super::classifier::{observed_local_initializer, ts_mask_literals_and_comments};
use super::parse::parse_on_worker;
use super::{TypeScriptAssertion, TypeScriptOwner, TypeScriptTest, source_type_for};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, BindingIdentifier, CallExpression, Expression, Function,
    IdentifierReference, ReturnStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// `area(2, 3)`, or `await area(2, 3)`, when the asserted local holds exactly
/// that call of the owner, called by its own name, by an `alias` or as a
/// member of an object. Type arguments, casts and parentheses around the call
/// are left out. Anything else, such as `area(2, 3) + 1`, is `None`. So is any
/// local of a test that waits through a matcher (`expect(p).resolves`): the
/// local is then a promise, which `toBe` never equals. So is a call that reads
/// a name the test binds twice.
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
    let (call, names) = parse_on_worker(&test.file, &wrapped, move |file, source, allocator| {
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
        let mut read = ReadNames::default();
        read.visit_arguments(&call.arguments);
        Some((format!("{wait}{callee}({arguments})"), read.0))
    })
    .ok()??;
    (!any_bound_twice(test, names)).then_some(call)
}

#[derive(Default)]
struct ReadNames(HashSet<String>);

impl<'a> Visit<'a> for ReadNames {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.0.insert(id.name.to_string());
    }
}

/// Whether the test binds one of `names` more than once, so that a call copied
/// to the assertion may read another value there.
fn any_bound_twice(test: &TypeScriptTest, names: HashSet<String>) -> bool {
    struct Bindings {
        names: HashSet<String>,
        seen: HashSet<String>,
        twice: bool,
    }
    impl<'a> Visit<'a> for Bindings {
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            if self.names.contains(id.name.as_str()) {
                self.twice |= !self.seen.insert(id.name.to_string());
            }
        }
    }
    if names.is_empty() {
        return false;
    }
    parse_on_worker(&test.file, &test.body_text, move |file, body, allocator| {
        let parsed = Parser::new(allocator, body, source_type_for(file)).parse();
        let mut bindings = Bindings {
            names,
            seen: HashSet::new(),
            twice: false,
        };
        bindings.visit_program(&parsed.program);
        parsed.panicked || bindings.twice
    })
    .unwrap_or(true)
}

fn parse_wrapped<'a>(
    file: &Path,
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

/// For each of `checks`, why one more assertion after it cannot help its test:
/// `returned` when nothing runs after it (`return expect(area(2, 3)).toBe(1);`),
/// `counted` when the test states how many assertions it makes
/// (`expect.assertions(1)`, `t.plan(1)`), `hook_counted` when a `beforeEach` of
/// the file does. `expect.hasAssertions()` only asks for
/// one. Each entry names its index in `checks`.
pub(super) fn second_checks(
    checks: &[(&TypeScriptTest, &TypeScriptAssertion)],
    sources: Option<&HashMap<PathBuf, String>>,
) -> Vec<(usize, &'static str)> {
    let mut by_file: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
    for (index, (test, _)) in checks.iter().enumerate() {
        by_file.entry(test.file.as_path()).or_default().push(index);
    }
    let mut found = Vec::new();
    for (path, indexes) in by_file {
        let source = sources.and_then(|files| files.get(path));
        let each = source.is_some_and(|source| each_test_counts_assertions(source));
        let file_code = std::cell::OnceCell::new();
        let file_code = || {
            file_code
                .get_or_init(|| {
                    source
                        .map(|source| compact_code(source))
                        .unwrap_or_default()
                })
                .as_str()
        };
        let mut returnable = Vec::new();
        for index in indexes {
            let (test, assertion) = checks[index];
            if counts_assertions(&test.body_text, file_code) {
                found.push((index, "counted"));
            } else if each {
                found.push((index, "hook_counted"));
            } else if test.body_text.contains("return")
                && let Some(at) = assertion.observed_start
            {
                returnable.push((index, at));
            }
        }
        // One parse of the file answers for all of its tests.
        if let Some(source) = source
            && !returnable.is_empty()
        {
            let returned = parse_on_worker(path, source, move |file, source, allocator| {
                let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
                returnable.retain(|(_, at)| {
                    let mut finder = Returned {
                        at: *at,
                        returned: false,
                    };
                    finder.visit_program(&parsed.program);
                    finder.returned
                });
                returnable
            });
            found.extend(
                returned
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(index, _)| (index, "returned")),
            );
        }
    }
    found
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

fn counts_assertions<'c>(body: &str, file_code: impl Fn() -> &'c str) -> bool {
    if !body.contains("assertions") && !body.contains("plan") {
        return false;
    }
    let code = compact_code(body);
    if code.contains("expect.assertions(") {
        return true;
    }
    // `t.plan(1)`, where the runner hands `t` to the test: the name is a
    // parameter of some function of the file, not an object of the test's own.
    code.match_indices(".plan(").any(|(at, _)| {
        let head = &code[..at];
        let start = head
            .rfind(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .map_or(0, |before| before + 1);
        let name = &head[start..];
        !name.is_empty() && !head[..start].ends_with('.') && is_parameter(file_code(), name)
    })
}

/// Whether some function in `code`, which holds no white space, has a parameter
/// `name`: `(t)=>`, `(t,done)=>`, `(t:TestContext)=>`, `function(t){`, `t=>`.
fn is_parameter(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        let after = &code[at + name.len()..];
        let (head, bare) = match code[..at].strip_suffix("async") {
            Some(head) => (head, true),
            None => (&code[..at], false),
        };
        if after.starts_with("=>") {
            return bare || head.ends_with(['(', ',']);
        }
        if bare || !head.ends_with(['(', ',']) || !after.starts_with([')', ',', ':']) {
            return false;
        }
        let mut depth = 1i32;
        let close = after.find(|c: char| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        });
        close.is_some_and(|close| {
            let body = &after[close + 1..];
            body.starts_with("=>") || body.starts_with('{')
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
