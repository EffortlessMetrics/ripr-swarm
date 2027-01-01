//! How a registered test's own callback can take a pasted assertion that
//! waits for a promise (#20219).
//!
//! A rejection suggestion is pasted into the related test, so the callback
//! that test hands to its runner decides which spellings are valid there. A
//! callback nested in it (`.then`, `waitFor`) does not.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, BindingIdentifier, CallExpression, Expression,
    FormalParameters, FunctionBody, IdentifierReference, Statement, StaticMemberExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::super::*;

/// Records what the repair packet may paste into the one related test it
/// targets. The target comes from the selector that the packet itself uses,
/// once the finding's rows and metadata are final, so nothing here can
/// describe another test (#20219).
///
/// - `typescript_repair_rejection_wait: <form> for <file>:<line>`, when a
///   rejection check may be suggested. `<form>` is `await`, `return`,
///   `expression` or `unavailable`.
/// - `typescript_repair_observed_scope: not_portable`, when the observed call
///   was read from another test and names something the target may not have.
pub(super) fn bind_target_test_evidence(
    finding: &mut Finding,
    tests: &[TypeScriptTest],
    owner_async: bool,
) {
    let Some(row) = crate::domain::typescript_script_preview_related_test(finding) else {
        return;
    };
    let file = normalized_path(&row.file);
    let mut lines = Vec::new();
    let oracle = row.oracle.as_deref();
    // A pasted check waits for a rejection when the related one does, or when
    // an error path of an `async` owner is asked for.
    if (owner_async && finding.probe.family == ProbeFamily::ErrorPath)
        || oracle.is_some_and(|text| text.contains("rejects") || text.contains("throwsAsync"))
    {
        let mut forms = tests
            .iter()
            .filter(|test| test.line == row.line && normalized_path(&test.file) == file)
            .map(|test| target_rejection_wait(&test.body_text, oracle));
        // Two registrations on one line that wait differently leave the
        // target unidentified.
        if let Some(first) = forms.next() {
            let form = if forms.all(|form| form == first) {
                first
            } else {
                "unavailable"
            };
            lines.push(format!(
                "typescript_repair_rejection_wait: {form} for {file}:{}",
                row.line
            ));
        }
    }
    // An `exposed` finding has no repair to paste it into.
    if finding.class != ExposureClass::Exposed
        && !observed_call_is_portable(finding, tests, &file, row.line)
    {
        lines.push("typescript_repair_observed_scope: not_portable".to_string());
    }
    finding.evidence.extend(lines);
}

/// Whether the observed call can be repeated in the test at `file:line`. It
/// always can in the test it was read from. From another test it must not name
/// a binding of that test; from another file it must name nothing but what it
/// calls and built-in values.
fn observed_call_is_portable(
    finding: &Finding,
    tests: &[TypeScriptTest],
    file: &str,
    line: usize,
) -> bool {
    let value = |prefix: &str| {
        finding
            .evidence
            .iter()
            .find_map(|entry| entry.strip_prefix(prefix))
    };
    let (Some(observed), Some((source_file, source_line))) = (
        value("typescript_oracle_observed: "),
        value("typescript_oracle_evidence_ref: ")
            .and_then(|reference| reference.rsplit_once(':'))
            .and_then(|(file, line)| Some((file, line.parse::<usize>().ok()?))),
    ) else {
        return true;
    };
    let Some(source) = tests
        .iter()
        .filter(|test| test.line <= source_line && normalized_path(&test.file) == source_file)
        .max_by_key(|test| test.line)
    else {
        return true;
    };
    if source_file == file && source.line == line {
        return true;
    }
    let Some(named) = names_in(observed) else {
        return false;
    };
    if source_file == file {
        let Some(local) = names_in(&source.body_text) else {
            return false;
        };
        named.read.iter().all(|name| !local.bound.contains(name))
    } else {
        const BUILT_IN: [&str; 12] = [
            "undefined",
            "NaN",
            "Infinity",
            "Math",
            "Number",
            "String",
            "Symbol",
            "Date",
            "Array",
            "Object",
            "JSON",
            "BigInt",
        ];
        named
            .read
            .iter()
            .all(|name| named.called.contains(name) || BUILT_IN.contains(&name.as_str()))
    }
}

#[derive(Default)]
struct Names {
    read: Vec<String>,
    called: Vec<String>,
    bound: Vec<String>,
}

fn names_in(source: &str) -> Option<Names> {
    [SourceType::ts(), SourceType::tsx()]
        .into_iter()
        .find_map(|source_type| {
            let allocator = Allocator::default();
            let parsed = Parser::new(&allocator, source, source_type).parse();
            if !parsed.errors.is_empty() {
                return None;
            }
            let mut names = Names::default();
            names.visit_program(&parsed.program);
            Some(names)
        })
}

impl<'a> Visit<'a> for Names {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let mut callee = &call.callee;
        while let Expression::StaticMemberExpression(member) = callee {
            callee = &member.object;
        }
        if let Expression::Identifier(ident) = callee {
            self.called.push(ident.name.to_string());
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
        self.read.push(ident.name.to_string());
    }

    fn visit_binding_identifier(&mut self, ident: &BindingIdentifier<'a>) {
        self.bound.push(ident.name.to_string());
    }
}

/// How the targeted test can wait for a pasted rejection check: its callback
/// decides, and an `async` callback keeps the related assertion's own form.
fn target_rejection_wait(registration: &str, oracle: Option<&str>) -> &'static str {
    sync_callback_rejection_wait(registration)
        .unwrap_or_else(|| oracle.map_or("await", assertion_rejection_wait))
}

/// The runner-completion form of rendered rejection assertion text. Only the
/// analyzer's bare throw oracle is unprefixed enough to mean an
/// expression-bodied arrow; other renderings keep the awaited form.
fn assertion_rejection_wait(text: &str) -> &'static str {
    let text = text.trim();
    if text.starts_with("return ") {
        "return"
    } else if matches!(
        text,
        "expect(...).rejects.toThrow()" | "expect(...).rejects.toThrowError()"
    ) {
        "expression"
    } else {
        "await"
    }
}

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
        let rows = row_table(&call.callee);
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
fn inline_callback_wait(
    call: &CallExpression<'_>,
    rows: Option<RowTable>,
) -> Option<Option<&'static str>> {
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

/// A row-table registration. `values` is the number of arguments each row
/// fills, where the table shows it.
#[derive(Clone, Copy)]
struct RowTable {
    values: Option<usize>,
}

fn row_table(callee: &Expression<'_>) -> Option<RowTable> {
    match callee {
        // A template table hands the callback one object per row.
        Expression::TaggedTemplateExpression(tagged) => Some(RowTable {
            values: is_each(&tagged.tag).then_some(1),
        }),
        Expression::CallExpression(table) => Some(RowTable {
            values: is_each(&table.callee)
                .then(|| table.arguments.first())
                .flatten()
                .and_then(values_per_row),
        }),
        _ => None,
    }
}

fn is_each(expression: &Expression<'_>) -> bool {
    matches!(expression, Expression::StaticMemberExpression(member) if member.property.name == "each")
}

/// An array of arrays of one length spreads that many arguments; an array of
/// other literals passes one.
fn values_per_row(table: &Argument<'_>) -> Option<usize> {
    let Expression::ArrayExpression(table) = table.as_expression()?.get_inner_expression() else {
        return None;
    };
    let mut values = None;
    for element in &table.elements {
        let count = match element {
            ArrayExpressionElement::SpreadElement(_) | ArrayExpressionElement::Elision(_) => {
                return None;
            }
            element => match element.as_expression()?.get_inner_expression() {
                Expression::ArrayExpression(row) => {
                    if row.elements.iter().any(ArrayExpressionElement::is_spread) {
                        return None;
                    }
                    row.elements.len()
                }
                Expression::StringLiteral(_)
                | Expression::NumericLiteral(_)
                | Expression::BooleanLiteral(_)
                | Expression::NullLiteral(_)
                | Expression::TemplateLiteral(_)
                | Expression::ObjectExpression(_) => 1,
                _ => return None,
            },
        };
        if values
            .replace(count)
            .is_some_and(|previous| previous != count)
        {
            return None;
        }
    }
    values
}

/// Whether a parameter is a `done` callback: named `done`, called, or handed
/// on as a value. In a row table the row's own values may be handed on, so
/// only a parameter past them counts. A context parameter (`t.is(..)`,
/// `ctx.expect(..)`) is only read through its members.
fn takes_done(
    params: &FormalParameters<'_>,
    body: &FunctionBody<'_>,
    rows: Option<RowTable>,
) -> bool {
    params.items.iter().enumerate().any(|(index, parameter)| {
        let Some(name) = parameter.pattern.get_identifier_name() else {
            return false;
        };
        let mut uses = ParameterUses {
            name: name.as_str(),
            called: false,
            handed_on: false,
        };
        uses.visit_function_body(body);
        let past_the_row = rows.is_none_or(|rows| rows.values.is_some_and(|count| index >= count));
        uses.name == "done" || uses.called || (past_the_row && uses.handed_on)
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
mod tests;
