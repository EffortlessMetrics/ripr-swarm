//! Test-local assertion helpers, read as the assertions they run (#9636).
//!
//! A test that calls a same-file `checkPass(50, true)` whose body is only
//! `assert.equal(passes(score), want)` runs exactly the assertion the helper
//! holds, with the call's literal arguments in place of the parameters. The
//! extractor reads assertions out of a test's own callback, so such a test
//! read as "0 related tests" and abstained.
//!
//! Like the suite-factory expansion (RIPR-SPEC-0243 rule 13), this pass
//! rewrites the file's source and lets the unchanged extractor run on it. Each
//! straight-line helper-call statement of a top-level test becomes the
//! helper's assertion statements with the literal arguments substituted, on
//! the same physical line, so no line number moves. It is credit-or-unknown
//! only: it adds no finding kind, and the rewritten assertions go through the
//! ordinary oracle admission, so a weak or unrecognised assertion is no
//! stronger than when written inline. Anything it cannot prove stays as
//! written and therefore stays unknown:
//!
//! - the helper is a top-level, non-exported, synchronous `function`, or a
//!   function held in a `const` (#21528), with
//!   plain identifier parameters (no defaults, rest, destructuring) whose
//!   body is only `assert...(...)` / `expect(...)...` call statements, and
//!   every mention of its name in the file is its declaration or a direct
//!   call;
//! - the call is a top-level statement of a top-level `test`/`it` callback
//!   that takes no parameters and holds only expression statements (no
//!   declaration can shadow what the helper's assertions read), with exactly
//!   as many literal arguments as the helper has parameters. A test in a
//!   `describe` whose callback takes no parameters and holds only expression
//!   statements counts too;
//! - a list or an object of literals is such an argument when the helper reads
//!   that parameter once, as a whole;
//! - a parameter appears in the helper's assertions only as a plain value
//!   (never as a member name, in a string or template, or assigned), and the
//!   assertions hold no closure or object literal;
//! - the file does not use `eval`, `with` or `\u` escapes.
//!
//! A helper defined in another file, passed as a value, called under a
//! condition or loop is never inlined.
//!
//! #17569: a value helper, `function textFor(n) { return badgeText(n); }`,
//! is read the same way. Its body is one single-line `return <expr>;`, and
//! each direct call of it with literal arguments inside such a test's
//! statements becomes `<expr>` with the arguments substituted, so
//! `expect(textFor(10)).toBe("9+")` reads as `expect(badgeText(10))...`. A
//! returned expression that is not a call, member read or identifier is
//! parenthesised so it keeps its precedence.
//! The same parameter, mention and substitution rules apply. A helper that
//! returns one literal (`() => 10`) holds nothing to read through and stays.

use super::named_helper::named_helper;
use super::oracle::is_literal_container_argument;
use super::suite_factory::SuiteFactoryExpansion;
use super::tests_extract::{
    byte_preserving_code_mask, file_is_opaque, identifier_occurrences, word_occurrences,
};
use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, Expression, Statement, UnaryOperator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::BTreeMap;

struct Helper {
    parameters: Vec<String>,
    /// Each assertion statement's source text and its masked text.
    statements: Vec<(String, String)>,
    /// A value helper's returned expression, source text and masked text
    /// (#17569); its `statements` are empty.
    returned: Option<(String, String)>,
    /// The returned expression is a call, member read or identifier, which
    /// binds as tightly as the call it replaces, so it needs no parentheses.
    returned_is_postfix: bool,
    /// The byte span of the whole declaration.
    declaration: std::ops::Range<usize>,
}

/// The source with each provable helper-call statement replaced, wrapped as an
/// expansion with no appended lines, or `None` when nothing qualifies.
pub(crate) fn inline_test_helpers(
    program: &[Statement<'_>],
    source: &str,
) -> Option<SuiteFactoryExpansion> {
    let (rewritten, _) = inline_with_helpers(program, source)?;
    Some(SuiteFactoryExpansion {
        source: finish(source, rewritten),
        call_lines: Vec::new(),
        covered: Vec::new(),
        reach_only_starts: Vec::new(),
    })
}

/// #17978: the rewritten source of [`inline_test_helpers`] with the
/// declaration of every helper blanked, when the rewrite left no call of any
/// helper: each declaration is then dead text, and what the helpers ran is
/// in the tests that called them. `None` when nothing was inlined, when a
/// call of a helper remains (under a condition, in a hook, with a
/// non-literal argument), or when a declaration's text is not found exactly
/// once in the rewrite.
pub(crate) fn inlined_source_without_helpers(
    program: &[Statement<'_>],
    source: &str,
) -> Option<String> {
    let (mut rewritten, helpers) = inline_with_helpers(program, source)?;
    let code = byte_preserving_code_mask(&rewritten)?;
    if code.len() != rewritten.len() {
        return None;
    }
    for (name, helper) in &helpers {
        if word_occurrences(&code, name).count() != 1 {
            return None;
        }
        let declaration = source.get(helper.declaration.clone())?;
        let mut found = rewritten.match_indices(declaration);
        let (Some((start, _)), None) = (found.next(), found.next()) else {
            return None;
        };
        let blank: String = declaration
            .chars()
            .map(|c| if c == '\n' { '\n' } else { ' ' })
            .collect();
        rewritten.replace_range(start..start + declaration.len(), &blank);
    }
    Some(rewritten)
}

fn inline_with_helpers(
    program: &[Statement<'_>],
    source: &str,
) -> Option<(String, BTreeMap<String, Helper>)> {
    let code = byte_preserving_code_mask(source)?;
    if code.len() != source.len() || file_is_opaque(&code) || source.contains("\\u") {
        return None;
    }
    let helpers = collect_helpers(program, source, &code);
    if helpers.is_empty() {
        return None;
    }
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for callback in test_bodies(program) {
        if !callback
            .iter()
            .all(|statement| matches!(statement, Statement::ExpressionStatement(_)))
        {
            continue;
        }
        for statement in callback {
            // #17569: value-helper calls anywhere in the statement.
            let mut calls = ValueHelperCalls {
                helpers: &helpers,
                source,
                found: Vec::new(),
            };
            calls.visit_statement(statement);
            for (start, end, replacement) in calls.found {
                edits.push((start, end, replacement));
            }
            let Some((name, arguments, start, end)) = helper_call(statement, source) else {
                continue;
            };
            let Some(helper) = helpers.get(name).filter(|helper| helper.returned.is_none()) else {
                continue;
            };
            if helper.parameters.len() != arguments.len()
                || !statement_owns_its_lines(source, start, end)
            {
                continue;
            }
            let Some(replacement) = substitute_all(helper, &arguments) else {
                continue;
            };
            edits.push((start, end, replacement));
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut rewritten = source.to_string();
    edits.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    for (start, end, replacement) in edits {
        rewritten.replace_range(start..end, &replacement);
    }
    Some((rewritten, helpers))
}

/// Test-only seam: a source carrying the marker gets a rewrite that cannot
/// parse, to exercise the caller's fall-back to the original source.
#[cfg(test)]
fn finish(source: &str, rewritten: String) -> String {
    if source.contains("ripr-test-force-parse-failure") {
        format!("{rewritten}\n)(")
    } else {
        rewritten
    }
}

#[cfg(not(test))]
fn finish(_source: &str, rewritten: String) -> String {
    rewritten
}

/// The callback of each test in `statements` and in the suites it holds. A
/// suite counts when its callback takes no parameter and holds only expression
/// statements, so nothing in it can shadow what a helper reads.
fn test_bodies<'s, 'a>(statements: &'s [Statement<'a>]) -> Vec<&'s [Statement<'a>]> {
    let mut bodies = Vec::new();
    let mut pending: Vec<&'s Statement<'a>> = statements.iter().rev().collect();
    while let Some(statement) = pending.pop() {
        if let Some(body) = test_callback_body(statement) {
            bodies.push(body);
        } else if let Some(suite) = callback_body(statement, &["describe", "suite"], false)
            && suite
                .iter()
                .all(|statement| matches!(statement, Statement::ExpressionStatement(_)))
        {
            pending.extend(suite.iter().rev());
        }
    }
    bodies
}

/// The statements of a top-level `test(title, () => {...})` / `it(...)`
/// callback with no parameters.
pub(super) fn test_callback_body<'s, 'a>(stmt: &'s Statement<'a>) -> Option<&'s [Statement<'a>]> {
    callback_body(stmt, &["test", "it"], false)
}

/// [`test_callback_body`], also for an `async` callback. Without an `await`
/// its statements run in the same order, so the caller must refuse one.
pub(super) fn test_callback_body_or_async<'s, 'a>(
    stmt: &'s Statement<'a>,
) -> Option<&'s [Statement<'a>]> {
    callback_body(stmt, &["test", "it"], true)
}

fn callback_body<'s, 'a>(
    stmt: &'s Statement<'a>,
    names: &[&str],
    async_too: bool,
) -> Option<&'s [Statement<'a>]> {
    let Statement::ExpressionStatement(statement) = stmt else {
        return None;
    };
    let Expression::CallExpression(call) = &statement.expression else {
        return None;
    };
    let Expression::Identifier(callee) = &call.callee else {
        return None;
    };
    if !names.contains(&callee.name.as_str()) || call.arguments.len() != 2 {
        return None;
    }
    match call.arguments.get(1)? {
        Argument::ArrowFunctionExpression(arrow)
            if (async_too || !arrow.r#async)
                && arrow.params.items.is_empty()
                && arrow.params.rest.is_none() =>
        {
            Some(arrow.body.statements.as_slice())
        }
        Argument::FunctionExpression(function)
            if (async_too || !function.r#async)
                && !function.generator
                && function.id.is_none()
                && function.params.items.is_empty()
                && function.params.rest.is_none() =>
        {
            function
                .body
                .as_ref()
                .map(|body| body.statements.as_slice())
        }
        _ => None,
    }
}

fn collect_helpers(
    program: &[Statement<'_>],
    source: &str,
    code: &str,
) -> BTreeMap<String, Helper> {
    let mut helpers = BTreeMap::new();
    for stmt in program {
        let Some(helper) = named_helper(stmt) else {
            continue;
        };
        if helper.params.rest.is_some() {
            continue;
        }
        let (name, body) = (helper.name, helper.body);
        let mut parameters = Vec::new();
        let mut plain = true;
        for parameter in &helper.params.items {
            match &parameter.pattern {
                BindingPattern::BindingIdentifier(identifier)
                    if parameter.initializer.is_none()
                        && !parameter.optional
                        && parameter.decorators.is_empty()
                        && parameter.accessibility.is_none()
                        && !parameter.readonly =>
                {
                    // A parameter named like the assertion root would be replaced
                    // by a literal and change what the statement calls.
                    plain &= !matches!(identifier.name.as_str(), "assert" | "expect");
                    parameters.push(identifier.name.to_string());
                }
                _ => plain = false,
            }
        }
        if !plain || !body.directives.is_empty() || body.statements.is_empty() {
            continue;
        }
        // `(n) => badgeText(n)` returns its body; `(n) => expect(..)` runs it.
        let returned_expression = match body.statements.as_slice() {
            [Statement::ReturnStatement(ret)] => ret.argument.as_ref(),
            [Statement::ExpressionStatement(only)]
                if helper.returns_body && !is_assertion_call(&only.expression) =>
            {
                Some(&only.expression)
            }
            _ => None,
        };
        let returned = returned_expression.and_then(|argument| {
            let span = argument.span();
            let (start, end) = (span.start as usize, span.end as usize);
            let (text, masked) = (source.get(start..end)?, code.get(start..end)?);
            // `() => 10` holds nothing to read through: its name says more.
            let is_plain_value = matches!(
                argument,
                Expression::NumericLiteral(_)
                    | Expression::StringLiteral(_)
                    | Expression::BooleanLiteral(_)
                    | Expression::NullLiteral(_)
            );
            (!text.contains('\n')
                && !is_plain_value
                && identifier_occurrences(masked, "this").next().is_none()
                && identifier_occurrences(masked, "arguments").next().is_none())
            .then(|| (text.to_string(), masked.to_string()))
        });
        let returned_is_postfix = matches!(
            returned_expression,
            Some(
                Expression::CallExpression(_)
                    | Expression::StaticMemberExpression(_)
                    | Expression::ComputedMemberExpression(_)
                    | Expression::Identifier(_)
            )
        );
        let mut statements = Vec::new();
        for statement in body.statements.iter().filter(|_| returned.is_none()) {
            let Statement::ExpressionStatement(expression) = statement else {
                plain = false;
                break;
            };
            if !is_assertion_call(&expression.expression) {
                plain = false;
                break;
            }
            let (start, end) = (expression.span.start as usize, expression.span.end as usize);
            let (Some(text), Some(masked)) = (source.get(start..end), code.get(start..end)) else {
                plain = false;
                break;
            };
            if text.contains('\n') {
                plain = false;
                break;
            }
            // `this` and `arguments` bind to the helper call, not the test.
            if identifier_occurrences(masked, "this").next().is_some()
                || identifier_occurrences(masked, "arguments").next().is_some()
            {
                plain = false;
                break;
            }
            statements.push((text.to_string(), masked.to_string()));
        }
        if !plain {
            continue;
        }
        // Declared once; every mention is the declaration or a direct call.
        let declared = program
            .iter()
            .filter(|other| {
                matches!(other, Statement::FunctionDeclaration(f)
                    if f.id.as_ref().is_some_and(|other_id| other_id.name == name))
            })
            .count();
        if declared > 1
            || !word_occurrences(code, name)
                .all(|at| at == helper.name_start || is_direct_call_at(code, at, name))
        {
            continue;
        }
        helpers.insert(
            name.to_string(),
            Helper {
                parameters,
                statements,
                returned,
                returned_is_postfix,
                declaration: helper.declaration.clone(),
            },
        );
    }
    helpers
}

/// `assert.x(...)`, `assert(...)`, `expect(...).x(...)`: a call whose callee
/// chain is rooted at `assert` or `expect`.
fn is_assertion_call(expression: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = expression else {
        return false;
    };
    let mut callee = &call.callee;
    loop {
        match callee {
            Expression::Identifier(identifier) => {
                return matches!(identifier.name.as_str(), "assert" | "expect");
            }
            Expression::StaticMemberExpression(member) => callee = &member.object,
            Expression::CallExpression(inner) => callee = &inner.callee,
            _ => return false,
        }
    }
}

fn is_direct_call_at(code: &str, at: usize, name: &str) -> bool {
    let before = code[..at].trim_end();
    let declares = before.strip_suffix("function").is_some_and(|rest| {
        !rest.ends_with(|ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
    });
    !before.ends_with(['.', '#', '*']) && !declares && code[at + name.len()..].starts_with('(')
}

/// Value-helper calls (#17569) in one test statement, as span edits.
struct ValueHelperCalls<'h> {
    helpers: &'h BTreeMap<String, Helper>,
    source: &'h str,
    found: Vec<(usize, usize, String)>,
}

impl<'a> Visit<'a> for ValueHelperCalls<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let replacement = (|| {
            let Expression::Identifier(callee) = &call.callee else {
                return None;
            };
            let helper = self.helpers.get(callee.name.as_str())?;
            let (text, masked) = helper.returned.as_ref()?;
            if call.type_arguments.is_some() || call.optional {
                return None;
            }
            let arguments = literal_arguments(&call.arguments, self.source)?;
            if arguments.len() != helper.parameters.len() {
                return None;
            }
            let (start, end) = (call.span.start as usize, call.span.end as usize);
            if self.source.get(start..end)?.contains('\n') {
                return None;
            }
            let expression = substitute(text, masked, &helper.parameters, &arguments)?;
            Some((
                start,
                end,
                if helper.returned_is_postfix {
                    expression
                } else {
                    format!("({expression})")
                },
            ))
        })();
        match replacement {
            // The helper's own arguments are literals: nothing inside to edit.
            Some(edit) => self.found.push(edit),
            None => walk::walk_call_expression(self, call),
        }
    }
}

/// The source text of each literal argument (negative numbers
/// parenthesised), or `None` when any argument is not a literal or a list or
/// object of literals on one line.
fn literal_arguments(arguments: &[Argument<'_>], source: &str) -> Option<Vec<String>> {
    let mut texts = Vec::new();
    for argument in arguments {
        let (span, negative) = match argument {
            Argument::NumericLiteral(literal) => (literal.span, false),
            Argument::StringLiteral(literal) => (literal.span, false),
            Argument::BooleanLiteral(literal) => (literal.span, false),
            Argument::NullLiteral(literal) => (literal.span, false),
            Argument::UnaryExpression(unary)
                if matches!(
                    unary.operator,
                    UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus
                ) && matches!(unary.argument, Expression::NumericLiteral(_)) =>
            {
                (unary.span, true)
            }
            list if is_literal_container_argument(list) => (list.span(), false),
            _ => return None,
        };
        let text = source.get(span.start as usize..span.end as usize)?;
        if text.contains('\n') {
            return None;
        }
        texts.push(if negative {
            format!("({text})")
        } else {
            text.to_string()
        });
    }
    Some(texts)
}

/// `name(literal, ...)` as an expression statement: the helper name, the
/// source text of each literal argument (negative numbers parenthesised), and
/// the statement's byte span.
fn helper_call<'s>(
    statement: &'s Statement<'_>,
    source: &str,
) -> Option<(&'s str, Vec<String>, usize, usize)> {
    let Statement::ExpressionStatement(expression) = statement else {
        return None;
    };
    let Expression::CallExpression(call) = &expression.expression else {
        return None;
    };
    let Expression::Identifier(callee) = &call.callee else {
        return None;
    };
    if call.type_arguments.is_some() || call.optional {
        return None;
    }
    let arguments = literal_arguments(&call.arguments, source)?;
    Some((
        callee.name.as_str(),
        arguments,
        expression.span.start as usize,
        expression.span.end as usize,
    ))
}

fn statement_owns_its_lines(source: &str, start: usize, end: usize) -> bool {
    let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = source[end..].find('\n').map_or(source.len(), |at| end + at);
    source[line_start..start].trim().is_empty()
        && source[end..line_end].trim().is_empty()
        && !source[start..end].contains('\n')
}

/// Whether the argument is a list or an object. Written twice it would be two
/// values, where the helper reads one.
fn is_container(argument: &str) -> bool {
    argument.starts_with(['[', '{'])
}

fn substitute_all(helper: &Helper, arguments: &[String]) -> Option<String> {
    let reads = |parameter: &str| -> usize {
        (helper.statements.iter())
            .map(|(_, masked)| identifier_occurrences(masked, parameter).count())
            .sum()
    };
    if (helper.parameters.iter().zip(arguments))
        .any(|(parameter, argument)| is_container(argument) && reads(parameter) > 1)
    {
        return None;
    }
    let mut parts = Vec::new();
    for (text, masked) in &helper.statements {
        let mut part = substitute(text, masked, &helper.parameters, arguments)?;
        if !part.trim_end().ends_with(';') {
            part.push(';');
        }
        parts.push(part);
    }
    Some(parts.join(" "))
}

fn substitute(
    text: &str,
    masked: &str,
    parameters: &[String],
    arguments: &[String],
) -> Option<String> {
    // Closures, object literals, templates and assignment can rebind or
    // capture a parameter name; none is read here.
    if text.len() != masked.len()
        || text.contains(['`', '{', '\\'])
        || ["=>", "function", "++", "--", "<<=", ">>="]
            .iter()
            .any(|needle| masked.contains(needle))
    {
        return None;
    }
    let mut without_comparisons = masked.to_string();
    for comparison in ["===", "!==", "==", "!=", "<=", ">="] {
        without_comparisons = without_comparisons.replace(comparison, "  ");
    }
    if without_comparisons.contains('=') {
        return None;
    }
    let mut spans: Vec<(usize, usize, usize)> = Vec::new();
    for (position, parameter) in parameters.iter().enumerate() {
        let any = word_occurrences(text, parameter).count();
        let in_code = word_occurrences(masked, parameter).count();
        let plain = identifier_occurrences(masked, parameter).count();
        // Every mention is a plain value in code: not inside a string or
        // comment, not a member name.
        if any != in_code || in_code != plain {
            return None;
        }
        let container = is_container(arguments.get(position)?);
        if container && plain > 1 {
            return None;
        }
        for at in identifier_occurrences(masked, parameter) {
            // `{` was refused, so a key or shorthand cannot occur; a ternary
            // `?:` or call argument keeps its operand.
            // A numeric literal cannot be a member object or callee
            // (`5.toFixed(1)` is a syntax error that would drop the file).
            let numeric = arguments
                .get(position)?
                .starts_with(|c: char| c.is_ascii_digit() || c == '(');
            let after = masked[at + parameter.len()..].trim_start();
            if (numeric || container) && after.starts_with(['.', '?', '[', '(']) {
                return None;
            }
            spans.push((at, at + parameter.len(), position));
        }
    }
    spans.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end, position) in spans {
        out.push_str(text.get(cursor..start)?);
        out.push_str(arguments.get(position)?);
        cursor = end;
    }
    out.push_str(text.get(cursor..)?);
    Some(out)
}
