//! A field the owner sets on the object it is given, read by the test after
//! the call (#23299).
//!
//! ```ts
//! export function f(o) { o.b = 3; }   // 3 was 4
//!
//! const o = { a: 1 };
//! f(o);
//! expect(o.b).toBe(3);
//! ```
//!
//! The value leaves the owner in its argument and not in its result. Both
//! versions of the owner are rewritten so that the changed statement returns
//! the value instead (`return (3);`), and are then run on the arguments the
//! test writes. The assertion is credited when the new version alone gives the
//! value it expects. A guard that the input does not enter, a value both
//! versions agree on and an expression the reader does not know give nothing.
//!
//! The rewrite holds only while nothing else can change that field: the owner
//! uses the parameter for field reads, field assignments and `return o` alone,
//! and the test makes the object from a literal, gives it to the owner once
//! and otherwise only names it in `expect(..)`.

use super::classifier::{ts_mask_literals_and_comments, ts_single_initializer};
use super::function_replacement::top_level_arguments;
use super::unseen_write::{arguments_at, is_name, names, roots};
use super::version_run::{OwnerVersions, PrimitiveMatch, versions_that_return};
use super::{TypeScriptAssertion, TypeScriptTest, parse_on_worker, source_type_for};
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentExpression, AssignmentTarget, CallExpression, Expression,
    ExpressionStatement, FormalParameters, Function, FunctionBody, IdentifierReference,
    ReturnStatement, SimpleAssignmentTarget, StaticMemberExpression, UnaryExpression,
    UnaryOperator, UpdateOperator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;
use std::ops::Range;
use std::path::Path;

/// Matchers that compare a value, or a whole object, exactly.
const EXACT_MATCHERS: [&str; 3] = ["toBe", "toEqual", "toStrictEqual"];

/// A changed line that sets one field of a parameter.
pub(super) struct FieldWrite {
    /// The position of the parameter.
    position: usize,
    /// `["c", "b"]` for `o.c.b = 3`.
    path: Vec<String>,
    /// Both versions, returning the value where they set the field.
    versions: OwnerVersions,
}

impl FieldWrite {
    /// The write of the one changed line, or `None` when the line does
    /// something else or another part of the owner can reach the field.
    pub(super) fn read(versions: &OwnerVersions) -> Option<Self> {
        let old = writes_of(&versions.file, &versions.old_source, &versions.old_line)?;
        let new = writes_of(&versions.file, &versions.new_source, &versions.new_line)?;
        if old.on_line.len() != new.on_line.len() {
            return None;
        }
        let mut changed = old
            .on_line
            .iter()
            .zip(&new.on_line)
            .filter(|(old, new)| old.text != new.text);
        let (old_write, new_write) = changed.next()?;
        if changed.next().is_some()
            || (old_write.position, &old_write.path) != (new_write.position, &new_write.path)
        {
            return None;
        }
        let old_source = old.returning(&versions.old_source, old_write)?;
        let new_source = new.returning(&versions.new_source, new_write)?;
        Some(Self {
            position: new_write.position,
            path: new_write.path.clone(),
            versions: OwnerVersions {
                file: versions.file.clone(),
                name: versions.name.clone(),
                old_line: old_source.1,
                new_line: new_source.1,
                old_source: old_source.0,
                new_source: new_source.0,
            },
        })
    }

    /// Whether `assertion` passes on the new version alone. `owner_names` are
    /// the names under which the test calls the owner.
    pub(super) fn is_pinned_by(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        owner_names: &[&str],
    ) -> bool {
        self.asserted_call(test, assertion, owner_names)
            .and_then(|(arguments, expected)| {
                versions_that_return(self.versions.clone(), &arguments, &expected)
            })
            .is_some_and(|answer| answer.raw == PrimitiveMatch::OnlyNew)
    }

    /// The arguments of the owner call that ran before `assertion`, without
    /// names, and the value it expects of the field.
    fn asserted_call(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        owner_names: &[&str],
    ) -> Option<(Vec<String>, String)> {
        if !EXACT_MATCHERS.contains(&assertion.matcher.as_str()) {
            return None;
        }
        let observed = assertion.observed_expression.as_deref()?.trim();
        let expected = assertion.expected_value_or_variant.as_deref()?.trim();
        let (_, object) = names(observed).next().filter(|(at, _)| *at == 0)?;
        let read = observed[object.len()..].replace("?.", ".").replace('!', "");
        let whole = read.is_empty();
        if !whole && read != format!(".{}", self.path.join(".")) {
            return None;
        }
        let made = ts_single_initializer(test, object)?;
        if !made.trim_start().starts_with('{') {
            return None;
        }
        let code = ts_mask_literals_and_comments(&test.body_text);
        let mut calls = owner_names.iter().flat_map(|name| {
            roots(&code, name).filter_map(|at| {
                let start = at + name.len();
                let given = arguments_at(&code, start)?;
                let written = test.body_text.get(start + 1..start + 1 + given.len())?;
                (top_level_arguments(given).get(self.position)?.trim() == object).then_some((
                    at,
                    start..start + given.len() + 2,
                    written,
                ))
            })
        });
        let (call, call_span, written) = calls.next()?;
        if calls.next().is_some() || !is_own_statement(&code[..call]) {
            return None;
        }
        // `f(o, o)`: the owner writes the same object under another name.
        if roots(code.get(call_span.clone())?, object).count() != 1 {
            return None;
        }
        // Every other mention declares the object or checks it.
        let mut declared = None;
        let mut asserted = None;
        for at in roots(&code, object) {
            if call_span.contains(&at) {
                continue;
            }
            let before = code[..at].trim_end();
            if before.ends_with("const") || before.ends_with("let") {
                declared = Some(at);
                continue;
            }
            let start = before.strip_suffix('(')?.len();
            let subject = arguments_at(&code, start)?;
            if !before[..start].ends_with("expect") || subject.contains(['(', '=', '+', '-']) {
                return None;
            }
            let after = start + subject.len() + 2;
            let is_this_one = test.body_text.get(start + 1..after - 1)?.trim() == observed
                && code[after..]
                    .trim_start()
                    .strip_prefix('.')
                    .and_then(|rest| rest.strip_prefix(assertion.matcher.as_str()))
                    .is_some_and(|rest| {
                        let open = code.len() - rest.len();
                        arguments_at(&code, open).is_some_and(|given| {
                            test.body_text
                                .get(open + 1..open + 1 + given.len())
                                .is_some_and(|given| given.trim() == expected)
                        })
                    });
            if is_this_one && asserted.is_none() {
                asserted = Some(start - "expect".len());
            }
        }
        if !runs_through(code.get(declared?..call)?) || !runs_through(code.get(call..asserted?)?) {
            return None;
        }
        let arguments = top_level_arguments(written)
            .into_iter()
            .map(|argument| {
                let argument = argument.trim();
                if argument == object {
                    return Some(made.clone());
                }
                if !is_name(argument) || is_constant_name(argument) {
                    return Some(argument.to_string());
                }
                let made = ts_single_initializer(test, argument)?;
                let is_shared = roots(&code, argument).count() != 2;
                (!is_shared || !made.contains(['{', '['])).then_some(made)
            })
            .collect::<Option<Vec<_>>>()?;
        let expected = if whole {
            self.path
                .iter()
                .try_fold(expected, |value, key| field_of(value, key))?
        } else {
            expected
        };
        Some((arguments, expected.to_string()))
    }
}

fn is_constant_name(name: &str) -> bool {
    matches!(name, "true" | "false" | "null" | "undefined")
}

/// Whether what follows `before` starts a statement, or is the value a
/// declaration keeps.
fn is_own_statement(before: &str) -> bool {
    let start = before.rfind([';', '{', '}', '\n']).map_or(0, |at| at + 1);
    let head = before[start..].trim();
    let head = head.strip_suffix("await").map_or(head, str::trim_end);
    head.is_empty()
        || head.strip_suffix('=').is_some_and(|declared| {
            declared
                .trim()
                .strip_prefix("const ")
                .is_some_and(|name| is_name(name.trim()))
        })
}

/// Whether `code` stays in one block and does not leave it early.
fn runs_through(code: &str) -> bool {
    let mut depth = 0usize;
    for ch in code.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(outer) => depth = outer,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0 && names(code).all(|(_, name)| !matches!(name, "return" | "throw"))
}

/// The value written under `key` in an object literal without a spread.
fn field_of<'a>(literal: &'a str, key: &str) -> Option<&'a str> {
    let fields = literal.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut found = None;
    for field in top_level_arguments(fields) {
        if field.trim().is_empty() {
            continue;
        }
        let (name, value) = field.split_once(':')?;
        if name.trim().trim_matches(['"', '\'']) == key && found.replace(value.trim()).is_some() {
            return None;
        }
    }
    found
}

/// One `o.a.b = value;` of the owner.
#[derive(Clone)]
struct Write {
    position: usize,
    path: Vec<String>,
    span: Span,
    /// The statement as written.
    text: String,
    /// The value the field gets.
    value: String,
    /// Whether the value is read without a call.
    is_plain: bool,
}

/// What the owner does with its parameters.
struct Writes {
    all: Vec<Write>,
    /// The writes that stand on the changed line.
    on_line: Vec<Write>,
    /// The fields read outside a write's own target.
    reads: Vec<(usize, Vec<String>)>,
    /// Parameters used as a whole, by position.
    escaped: Vec<usize>,
}

impl Writes {
    /// `source` with `write` returning its value, and the span of the new
    /// statement. Other writes are left out.
    fn returning(&self, source: &str, write: &Write) -> Option<(String, Range<u32>)> {
        let position = write.position;
        let is_prefix =
            |read: &[String]| read.len() < write.path.len() && write.path.starts_with(read);
        if self.escaped.contains(&position)
            || self
                .reads
                .iter()
                .any(|(owner, read)| *owner == position && is_prefix(read))
        {
            return None;
        }
        let mut changed = source.to_string();
        let mut span = None;
        // From the last one up, so that earlier offsets stay right.
        for other in self.all.iter().rev() {
            let range = other.span.start as usize..other.span.end as usize;
            if other.span == write.span {
                let text = format!("return ({}\n);", other.value);
                let start = other.span.start;
                span = Some(start..start + u32::try_from(text.len()).ok()?);
                changed.replace_range(range, &text);
                continue;
            }
            let overlaps = other.position == position
                && (other.path.starts_with(&write.path) || write.path.starts_with(&other.path));
            let is_read = self.reads.iter().any(|(owner, read)| {
                *owner == other.position && read.first() == other.path.first()
            });
            if overlaps || is_read || !other.is_plain {
                return None;
            }
            // Spaces keep every offset.
            changed.replace_range(range, &format!("{:>1$}", ";", other.text.len()));
        }
        Some((changed, span?))
    }
}

/// The writes to parameters in the top-level function around `line`.
fn writes_of(path: &Path, source: &str, line: &Range<u32>) -> Option<Writes> {
    let line = line.clone();
    parse_on_worker(path, source, move |path, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(path)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut owners = Owners {
            source,
            line,
            found: Vec::new(),
        };
        owners.visit_program(&parsed.program);
        let found = owners.found.pop()?;
        owners.found.is_empty().then_some(found)
    })
    .ok()
    .flatten()
}

/// Finds the outermost functions that hold the changed line.
struct Owners<'s> {
    source: &'s str,
    line: Range<u32>,
    found: Vec<Writes>,
}

impl Owners<'_> {
    fn read(&mut self, parameters: &FormalParameters<'_>, body: &FunctionBody<'_>) {
        if body.span.start > self.line.end || body.span.end < self.line.start {
            return;
        }
        let mut reader = BodyReader {
            source: self.source,
            line: self.line.clone(),
            parameters: parameters
                .items
                .iter()
                .map(|parameter| {
                    parameter
                        .pattern
                        .get_identifier_name()
                        .map(|name| name.to_string())
                })
                .collect(),
            writes: Writes {
                all: Vec::new(),
                on_line: Vec::new(),
                reads: Vec::new(),
                escaped: Vec::new(),
            },
        };
        reader.visit_function_body(body);
        self.found.push(reader.writes);
    }
}

impl<'a> Visit<'a> for Owners<'_> {
    fn visit_function(&mut self, function: &Function<'a>, _flags: ScopeFlags) {
        if let Some(body) = &function.body {
            self.read(&function.params, body);
        }
    }

    fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
        if !function.expression {
            self.read(&function.params, &function.body);
        }
    }
}

struct BodyReader<'s> {
    source: &'s str,
    line: Range<u32>,
    parameters: Vec<Option<String>>,
    writes: Writes,
}

impl BodyReader<'_> {
    fn position(&self, name: &str) -> Option<usize> {
        self.parameters
            .iter()
            .position(|parameter| parameter.as_deref() == Some(name))
    }

    /// The parameter and the fields of `o.a.b`.
    fn field(&self, member: &StaticMemberExpression<'_>) -> Option<(usize, Vec<String>)> {
        let mut path = vec![member.property.name.to_string()];
        let mut object = member.object.get_inner_expression();
        while let Expression::StaticMemberExpression(inner) = object {
            path.push(inner.property.name.to_string());
            object = inner.object.get_inner_expression();
        }
        let Expression::Identifier(root) = object else {
            return None;
        };
        path.reverse();
        Some((self.position(root.name.as_str())?, path))
    }

    fn text(&self, span: Span) -> String {
        self.source
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default()
            .to_string()
    }

    fn keep(&mut self, target: (usize, Vec<String>), span: Span, value: String) {
        let text = self.text(span);
        let is_plain = !ts_mask_literals_and_comments(&value).contains(['(', '`', '=']);
        let write = Write {
            position: target.0,
            path: target.1,
            span,
            text,
            value,
            is_plain,
        };
        if span.start <= self.line.end && span.end >= self.line.start {
            self.writes.on_line.push(write.clone());
        }
        self.writes.all.push(write);
    }

    /// `o.a = value` or `o.a += value`.
    fn assigned(&mut self, assignment: &AssignmentExpression<'_>, span: Span) -> bool {
        let AssignmentTarget::StaticMemberExpression(member) = &assignment.left else {
            return false;
        };
        let Some(target) = self.field(member) else {
            return false;
        };
        let right = self.text(assignment.right.span());
        let operator = assignment.operator.as_str().trim_end_matches('=');
        let value = if operator.is_empty() {
            right
        } else {
            format!("{} {operator} ({right}\n)", self.text(member.span))
        };
        self.keep(target, span, value);
        true
    }
}

impl<'a> Visit<'a> for BodyReader<'_> {
    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        match statement.expression.get_inner_expression() {
            Expression::AssignmentExpression(assignment)
                if self.assigned(assignment, statement.span) =>
            {
                self.visit_expression(&assignment.right);
            }
            Expression::UpdateExpression(update) => {
                let target = match &update.argument {
                    SimpleAssignmentTarget::StaticMemberExpression(member) => {
                        self.field(member).map(|field| (field, member.span))
                    }
                    _ => None,
                };
                let Some((target, member)) = target else {
                    walk::walk_expression_statement(self, statement);
                    return;
                };
                let operator = match update.operator {
                    UpdateOperator::Increment => '+',
                    UpdateOperator::Decrement => '-',
                };
                let value = format!("{} {operator} 1", self.text(member));
                self.keep(target, statement.span, value);
            }
            _ => walk::walk_expression_statement(self, statement),
        }
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        // `x = o.a = 1` or `[o.a] = xs`: a write that is no statement.
        self.escape_all_in(assignment.left.span());
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_update_expression(&mut self, update: &oxc_ast::ast::UpdateExpression<'a>) {
        self.escape_all_in(update.argument.span());
        walk::walk_update_expression(self, update);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            self.escape_all_in(unary.argument.span());
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_for_statement_left(&mut self, left: &oxc_ast::ast::ForStatementLeft<'a>) {
        self.escape_all_in(left.span());
        walk::walk_for_statement_left(self, left);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // `o.save()` can change any field of `o`.
        self.escape_all_in(call.callee.span());
        walk::walk_call_expression(self, call);
    }

    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        let is_parameter = matches!(
            statement.argument.as_ref().map(Expression::get_inner_expression),
            Some(Expression::Identifier(name)) if self.position(name.name.as_str()).is_some()
        );
        if !is_parameter {
            walk::walk_return_statement(self, statement);
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        match self.field(member) {
            Some(read) => self.writes.reads.push(read),
            None => walk::walk_static_member_expression(self, member),
        }
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        if let Some(position) = self.position(name.name.as_str()) {
            self.writes.escaped.push(position);
        }
    }
}

impl BodyReader<'_> {
    /// Counts every parameter named in `span` as used in a way that is not
    /// followed.
    fn escape_all_in(&mut self, span: Span) {
        let code = ts_mask_literals_and_comments(&self.text(span));
        for (position, name) in self.parameters.iter().enumerate() {
            if let Some(name) = name
                && roots(&code, name).next().is_some()
            {
                self.writes.escaped.push(position);
            }
        }
    }
}
