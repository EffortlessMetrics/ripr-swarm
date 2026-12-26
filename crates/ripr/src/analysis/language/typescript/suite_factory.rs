//! RIPR-SPEC-0243 rule 13: a suite factory called with its arguments.
//!
//! `function runAverageSuite(name, impl) { describe(name, () => { ... impl(x)
//! ... }) }` registers nothing until `runAverageSuite("average", average)`
//! runs it, and the assertions reach the owner only through the parameter.
//! Rather than model parameter binding in the extractor, each eligible call
//! is expanded: the factory's statements, with each parameter replaced by the
//! argument text, are appended to the source as ordinary top-level
//! statements, and the unchanged extractor runs on that source. The
//! conditions below keep the replacement a plain renaming; anything else
//! leaves the call unexpanded, and its tests stay unextracted as before.

use super::tests_extract::{identifier_occurrences, word_occurrences};
use super::*;
use oxc_ast::ast::{Argument, Expression, Function, Statement};

mod callback_wrapper;

/// Calls expanded per file, so a file of many calls cannot multiply its test
/// index without bound.
const MAX_EXPANSIONS: usize = 8;

/// The source with the expansions appended, and where each expansion starts.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct SuiteFactoryExpansion {
    pub(crate) source: String,
    /// `(first line of an appended expansion, line of the call it came from)`,
    /// ascending. A test found on an appended line reports the call's line.
    pub(crate) call_lines: Vec<(usize, usize)>,
    /// Byte spans represented by the appended copies: fully covered factory
    /// declarations and expanded callback-wrapper call statements.
    #[serde(with = "range_vec")]
    pub(crate) covered: Vec<std::ops::Range<usize>>,
    /// Appended starts whose tests have already had their assertions withheld
    /// by the time the extraction is cached.
    #[serde(skip)]
    pub(crate) reach_only_starts: Vec<usize>,
}

/// `std::ops::Range<usize>` serializes as an inclusive-looking `(start, end)`
/// pair; the serialized spelling is on-disk cache identity (#10725).
mod range_vec {
    pub(super) fn serialize<S: serde::Serializer>(
        ranges: &[std::ops::Range<usize>],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_seq(ranges.iter().map(|range| (range.start, range.end)))
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<Vec<std::ops::Range<usize>>, D::Error> {
        let pairs: Vec<(usize, usize)> = serde::Deserialize::deserialize(d)?;
        Ok(pairs.into_iter().map(|(start, end)| start..end).collect())
    }
}

impl SuiteFactoryExpansion {
    /// The line a test found at `line` of the expanded source reports.
    pub(crate) fn reported_line(&self, line: usize) -> usize {
        self.call_line_of(line).unwrap_or(line)
    }

    /// The line of the call a test starting at `line` of the expanded source
    /// was expanded from, or `None` for a test written out in the file.
    pub(crate) fn call_line_of(&self, line: usize) -> Option<usize> {
        call_line_in(&self.call_lines, line)
    }

    pub(crate) fn is_reach_only(&self, line: usize) -> bool {
        !self.reach_only_starts.is_empty()
            && self
                .call_lines
                .iter()
                .rev()
                .find(|(start, _)| *start <= line)
                .is_some_and(|(start, _)| self.reach_only_starts.contains(start))
    }

    /// The expanded source with each covered span blanked, so
    /// a count of the calls the file's tests contain finds each factory call
    /// once per expansion and the declaration's own text not at all.
    pub(crate) fn snapshot_source(&self) -> String {
        super::tests_extract::blank_ranges(&self.source, &self.covered)
    }
}

/// The call line of the last expansion starting at or before `line`.
pub(crate) fn call_line_in(call_lines: &[(usize, usize)], line: usize) -> Option<usize> {
    call_lines
        .iter()
        .rev()
        .find(|(start, _)| *start <= line)
        .map(|(_, call_line)| *call_line)
}

struct Factory<'a> {
    name: &'a str,
    params: Vec<&'a str>,
    /// The body statements' source text, one statement per line.
    body: String,
}

/// Expand every eligible suite-factory call of a top-level function
/// declaration. `None` when nothing expands, which leaves extraction as is.
pub(crate) fn expand_suite_factories(
    program: &[Statement<'_>],
    source: &str,
) -> Option<SuiteFactoryExpansion> {
    // An escaped spelling of a name is invisible to the mention count below.
    // Inside a string, template or regex literal an escape spells no name
    // (#10439: pathe's glob suite holds `"\u{5}"` in a test's data).
    if escape_outside_literals(program, source) {
        return None;
    }
    let lines = SourceText::new(source);
    let mut expanded = source.to_string();
    let mut call_lines = Vec::new();
    let mut covered = Vec::new();
    let mut reach_only_starts = Vec::new();
    for stmt in program {
        if call_lines.len() >= MAX_EXPANSIONS {
            break;
        }
        let Statement::FunctionDeclaration(function) = stmt else {
            continue;
        };
        let Some(factory) = factory_of(function, source) else {
            continue;
        };
        let calls: Vec<&oxc_ast::ast::CallExpression<'_>> = program
            .iter()
            .filter_map(|stmt| factory_call(stmt, factory.name))
            .collect();
        // Every mention is the declaration or one of the calls: no
        // reassignment, export, alias or call from inside another function.
        if calls.is_empty() || word_occurrences(source, factory.name).count() != 1 + calls.len() {
            continue;
        }
        let mut expanded_calls = 0;
        for call in &calls {
            if call_lines.len() >= MAX_EXPANSIONS {
                break;
            }
            let Some(text) = substituted_body(&factory, call, source) else {
                continue;
            };
            expanded.push('\n');
            let start = expanded.matches('\n').count() + 1;
            expanded.push_str(&text);
            call_lines.push((start, lines.line_for_offset(call.span.start as usize)));
            expanded_calls += 1;
        }
        if expanded_calls == calls.len() {
            covered.push(function.span.start as usize..function.span.end as usize);
        }
    }
    let remaining = MAX_EXPANSIONS.saturating_sub(call_lines.len());
    if remaining != 0 {
        let mut helper_uses = std::collections::BTreeMap::<(u32, u32), usize>::new();
        for expansion in callback_wrapper::expansions(program, source).take(remaining) {
            expanded.push('\n');
            let start = expanded.matches('\n').count() + 1;
            expanded.push_str(&expansion.text);
            call_lines.push((start, lines.line_for_offset(expansion.call.start as usize)));
            if expansion.reach_only {
                reach_only_starts.push(start);
            }
            covered.push(expansion.call.start as usize..expansion.call.end as usize);
            covered.extend(
                expansion
                    .covered
                    .into_iter()
                    .map(|span| span.start as usize..span.end as usize),
            );
            if let Some((span, uses)) = expansion.shared_helper {
                let read = helper_uses.entry((span.start, span.end)).or_default();
                *read += 1;
                if *read == uses {
                    covered.push(span.start as usize..span.end as usize);
                }
            }
        }
    }
    (!call_lines.is_empty()).then_some(SuiteFactoryExpansion {
        source: expanded,
        call_lines,
        covered,
        reach_only_starts,
    })
}

/// Spans of the literals whose text spells no identifier.
#[derive(Default)]
struct LiteralSpans(Vec<(usize, usize)>);

impl<'a> oxc_ast_visit::Visit<'a> for LiteralSpans {
    fn visit_string_literal(&mut self, literal: &oxc_ast::ast::StringLiteral<'a>) {
        self.0
            .push((literal.span.start as usize, literal.span.end as usize));
    }
    fn visit_template_element(&mut self, element: &oxc_ast::ast::TemplateElement<'a>) {
        self.0
            .push((element.span.start as usize, element.span.end as usize));
    }
    fn visit_reg_exp_literal(&mut self, literal: &oxc_ast::ast::RegExpLiteral<'a>) {
        self.0
            .push((literal.span.start as usize, literal.span.end as usize));
    }
}

/// `\u` anywhere but inside a string, template or regex literal: in an
/// identifier (or a comment, which is not told apart and refuses as well).
fn escape_outside_literals(program: &[Statement<'_>], source: &str) -> bool {
    if !source.contains("\\u") {
        return false;
    }
    let mut literals = LiteralSpans::default();
    for stmt in program {
        oxc_ast_visit::Visit::visit_statement(&mut literals, stmt);
    }
    literals.0.sort_unstable();
    let mut at = 0;
    for (start, end) in literals.0 {
        if start < at {
            continue;
        }
        if source.get(at..start).is_none_or(|gap| gap.contains("\\u")) {
            return true;
        }
        at = end;
    }
    source.get(at..).is_none_or(|rest| rest.contains("\\u"))
}

/// A function whose parameters are plain names and whose body is only call
/// statements (registrations and hooks): no declaration, return or control
/// flow, so splicing the statements out of it changes nothing else.
fn factory_of<'a>(function: &'a Function<'_>, source: &str) -> Option<Factory<'a>> {
    let name = function.id.as_ref()?.name.as_str();
    let body = function.body.as_ref()?;
    if function.generator
        || function.r#async
        || function.params.rest.is_some()
        || !body.directives.is_empty()
        || body.statements.is_empty()
    {
        return None;
    }
    let params = function
        .params
        .items
        .iter()
        .map(|param| {
            // A default value is not a plain parameter: its pattern is still the
            // bare name.
            if param.initializer.is_some() {
                return None;
            }
            super::owners::binding_identifier_name(&param.pattern)
        })
        .collect::<Option<Vec<_>>>()?;
    if params
        .iter()
        .enumerate()
        .any(|(at, param)| params[..at].contains(param))
    {
        return None;
    }
    let mut text = Vec::new();
    for stmt in &body.statements {
        let Statement::ExpressionStatement(statement) = stmt else {
            return None;
        };
        if !matches!(statement.expression, Expression::CallExpression(_)) {
            return None;
        }
        text.push(source.get(statement.span.start as usize..statement.span.end as usize)?);
    }
    Some(Factory {
        name,
        params,
        body: text.join("\n"),
    })
}

/// `name(...)` as a top-level expression statement, without type arguments
/// or spread.
fn factory_call<'s, 'a>(
    stmt: &'s Statement<'a>,
    name: &str,
) -> Option<&'s oxc_ast::ast::CallExpression<'a>> {
    let Statement::ExpressionStatement(statement) = stmt else {
        return None;
    };
    let Expression::CallExpression(call) = &statement.expression else {
        return None;
    };
    let Expression::Identifier(callee) = &call.callee else {
        return None;
    };
    (callee.name == name && !call.optional && call.type_arguments.is_none()).then_some(&**call)
}

/// The factory body with each parameter replaced by its argument, or `None`
/// when any parameter use is not a plain reference to that argument.
///
/// A parameter bound to an identifier must be used only as a callee
/// (`impl(...)`); one bound to a string or number literal only as an
/// argument (`describe(name, ...)`). The body may not rebind the parameter or
/// already mention the argument's name, so the renaming captures nothing.
fn substituted_body(
    factory: &Factory<'_>,
    call: &oxc_ast::ast::CallExpression<'_>,
    source: &str,
) -> Option<String> {
    if call.arguments.len() != factory.params.len() {
        return None;
    }
    let body = &factory.body;
    let code = code_bytes(body)?;
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for (param, argument) in factory.params.iter().zip(&call.arguments) {
        let (replacement, as_callee) = match argument {
            Argument::Identifier(identifier) => (identifier.name.to_string(), true),
            Argument::StringLiteral(literal) => (span_text(source, literal.span)?, false),
            Argument::NumericLiteral(literal) => (span_text(source, literal.span)?, false),
            _ => return None,
        };
        if as_callee && word_occurrences(body, &replacement).next().is_some() {
            return None;
        }
        if super::related_tests::local_identifier_declared_in_test_body(body, param) {
            return None;
        }
        let hits: Vec<usize> = word_occurrences(body, param).collect();
        if hits.len() != identifier_occurrences(body, param).count()
            || hits.iter().any(|at| !code[*at])
        {
            return None;
        }
        for at in hits {
            let before = body[..at].trim_end();
            let after = body[at + param.len()..].trim_start();
            let plain = if as_callee {
                after.starts_with('(') && !before.ends_with(['"', '\'', '`'])
            } else {
                before.ends_with(['(', ',']) && after.starts_with([',', ')'])
            };
            if !plain {
                return None;
            }
            edits.push((at, at + param.len(), replacement.clone()));
        }
    }
    edits.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    let mut text = body.clone();
    for (start, end, replacement) in edits {
        text.replace_range(start..end, &replacement);
    }
    Some(text)
}

fn span_text(source: &str, span: oxc_span::Span) -> Option<String> {
    source
        .get(span.start as usize..span.end as usize)
        .map(str::to_string)
}

/// Per byte of `body`: `true` outside string, template and comment text.
/// `None` for a bare `/` (a regex or a division), which this scan does not
/// classify; a parameter spelled inside text the runner reads as data must
/// not be renamed, because that would change an expected value or title.
pub(super) fn code_bytes(body: &str) -> Option<Vec<bool>> {
    let bytes = body.as_bytes();
    let mut code = vec![true; bytes.len()];
    let mut at = 0;
    while at < bytes.len() {
        let end = match bytes[at] {
            quote @ (b'\'' | b'"' | b'`') => {
                let mut end = at + 1;
                while end < bytes.len() && bytes[end] != quote {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                end + 1
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                body[at..].find('\n').map_or(bytes.len(), |n| at + n)
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => body[at + 2..]
                .find("*/")
                .map_or(bytes.len(), |n| at + n + 4),
            b'/' => return None,
            _ => {
                at += 1;
                continue;
            }
        };
        let end = end.min(bytes.len());
        code[at..end].fill(false);
        at = end;
    }
    Some(code)
}
