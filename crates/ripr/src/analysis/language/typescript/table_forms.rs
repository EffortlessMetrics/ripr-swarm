//! Two more spellings of an `it.each([..])` table (#21890).
//!
//! ```ts
//! it.each`
//!   n     | want
//!   ${49} | ${false}
//! `("$n", ({ n, want }) => { expect(free(n)).toBe(want); });
//!
//! describe.each([[49, false]])("%d", (n, want) => {
//!   it("w", () => { expect(free(n)).toBe(want); });
//! });
//! ```
//!
//! The first was never linked to `free`, and the rows of the second were not
//! read. Like the inline-`require` pass, this rewrites the file's source to the
//! array form and lets the unchanged extractor and row readers run on it. No
//! line number moves, and [`Rewritten`] leads an offset back to the file.
//!
//! A tagged table becomes the array of row objects that Vitest and Jest build
//! from it. A `describe.each` table moves to each test of the suite, which is
//! the same run only when nothing but those tests can see or change a row, so
//! the suite is left as it is when:
//!
//! - anything but a plain test with a literal title names a row value (a hook,
//!   a `const`, a helper, or a test with a parameter or table of its own);
//! - the suite writes a row or hands a row object on, or a row holds more than
//!   plain literals, so that one test could change what the next one reads;
//! - the suite declares a row value's name again, which would clash with the
//!   parameter once it moves to the test.

use super::tests_extract::{byte_preserving_code_mask, file_is_opaque, runtime_expression};
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast::{
    Argument, ArrayExpression, BindingIdentifier, BindingPattern, CallExpression, Expression,
    FormalParameters, IdentifierReference, ImportDeclaration, ObjectPropertyKind, Program,
    Statement, StaticMemberExpression, TaggedTemplateExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use std::ops::Range;

/// Runners that build one object per row of a tagged table.
const TABLE_RUNNERS: [&str; 2] = ["vitest", "@jest/globals"];
const MAX_SUITE_TESTS: usize = 64;
const MAX_TABLE_BYTES: usize = 8 * 1024;
const MAX_TABLE_COLUMNS: usize = 64;

type Edit = (Range<usize>, String);

/// A source with its tables moved, and what it takes to find a place of it in
/// the file.
pub(crate) struct Rewritten {
    pub(crate) text: String,
    /// The replaced ranges of each step's input with the length of the new
    /// text, in source order; the steps in the order they ran.
    steps: Vec<Vec<(Range<usize>, usize)>>,
}

impl Rewritten {
    /// `text`, which has every byte it keeps where the file has it.
    pub(crate) fn in_place(text: String) -> Self {
        Self {
            text,
            steps: Vec::new(),
        }
    }

    /// `source` with each range replaced, or `None` when no edit changes it or
    /// two overlap.
    pub(crate) fn of_edits(source: &str, mut edits: Vec<Edit>) -> Option<Self> {
        if edits.is_empty() {
            return None;
        }
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let mut out = String::with_capacity(source.len());
        let mut at = 0;
        let mut step = Vec::with_capacity(edits.len());
        for (range, text) in edits {
            // Edits that overlap are not read.
            out.push_str(source.get(at..range.start)?);
            out.push_str(&text);
            at = range.end;
            step.push((range, text.len()));
        }
        out.push_str(source.get(at..)?);
        Some(Self {
            text: out,
            steps: vec![step],
        })
    }

    /// This text after `next` ran on it.
    pub(crate) fn then(mut self, next: Self) -> Self {
        self.steps.extend(next.steps);
        Self {
            text: next.text,
            steps: self.steps,
        }
    }

    /// The offset in the file of `len` bytes at `start` that no step wrote.
    pub(crate) fn original_offset(&self, start: usize, len: usize) -> Option<usize> {
        self.steps.iter().rev().try_fold(start, |start, edits| {
            // `written` bytes stand where the step's input had `replaced`.
            let (mut written, mut replaced) = (0, 0);
            for (range, new) in edits {
                let at = range.start - replaced + written;
                if start + len <= at {
                    break;
                }
                if start < at + new {
                    return None;
                }
                written += new;
                replaced += range.len();
            }
            Some(start - written + replaced)
        })
    }
}

/// Whether the file may hold one of the two forms, however it is spaced.
pub(crate) fn may_hold_table_form(source: &str) -> bool {
    source.contains("each") && (source.contains('`') || source.contains("describe"))
}

/// The source with every readable tagged table in array form.
pub(crate) fn tagged_tables_as_arrays(program: &Program<'_>, source: &str) -> Option<Rewritten> {
    rewrite(program, source, |forms, call| {
        forms.tagged_table(call);
    })
}

/// The source with the table of every readable `describe.each` suite moved to
/// the suite's tests.
pub(crate) fn suite_tables_as_test_tables(
    program: &Program<'_>,
    source: &str,
) -> Option<Rewritten> {
    rewrite(program, source, |forms, call| {
        if let Some(edits) = forms.suite_table(call) {
            forms.edits.extend(edits);
        }
    })
}

fn rewrite(
    program: &Program<'_>,
    source: &str,
    read: impl Fn(&mut Forms<'_>, &CallExpression<'_>),
) -> Option<Rewritten> {
    let code = byte_preserving_code_mask(source)?;
    if code.len() != source.len() || file_is_opaque(&code) {
        return None;
    }
    let mut imports = OtherRunners(Vec::new());
    imports.visit_program(program);
    let mut forms = Forms {
        source,
        other_runners: imports.0,
        comments: program
            .comments
            .iter()
            .map(|comment| comment.span)
            .collect(),
        edits: Vec::new(),
    };
    let mut calls = Calls {
        forms: &mut forms,
        read,
    };
    calls.visit_program(program);
    Rewritten::of_edits(source, forms.edits)
}

/// Names a file imports from anything but [`TABLE_RUNNERS`].
struct OtherRunners(Vec<String>);

impl<'a> Visit<'a> for OtherRunners {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if !TABLE_RUNNERS.contains(&import.source.value.as_str()) {
            let locals = import.specifiers.iter().flatten();
            self.0
                .extend(locals.map(|specifier| specifier.local().name.to_string()));
        }
    }
}

struct Calls<'f, 's, F> {
    forms: &'f mut Forms<'s>,
    read: F,
}

impl<'a, F: Fn(&mut Forms<'_>, &CallExpression<'_>)> Visit<'a> for Calls<'_, '_, F> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let before = self.forms.edits.len();
        (self.read)(self.forms, call);
        if self.forms.edits.len() == before {
            walk::walk_call_expression(self, call);
        } else {
            // The table is replaced. The callback can hold another one.
            self.visit_arguments(&call.arguments);
        }
    }
}

struct Forms<'s> {
    source: &'s str,
    other_runners: Vec<String>,
    comments: Vec<Span>,
    edits: Vec<Edit>,
}

impl Forms<'_> {
    fn text(&self, span: Span) -> Option<&str> {
        self.source.get(span.start as usize..span.end as usize)
    }

    /// `text` on one line, or `None` when it holds a comment or a literal that
    /// a line break belongs to.
    fn one_line(&self, span: Span) -> Option<String> {
        let text = self.text(span)?;
        let holds_comment = self
            .comments
            .iter()
            .any(|comment| comment.start < span.end && span.start < comment.end);
        if text.len() > MAX_TABLE_BYTES || holds_comment {
            return None;
        }
        if text.contains('\n') && (text.contains('`') || text.contains("\\\n")) {
            return None;
        }
        Some(text.lines().map(str::trim).collect::<Vec<_>>().join(" "))
    }

    /// Whether `callee` is `<root>.each` or `<root>.<modifier>.each` of a
    /// runner root that builds tables the way Vitest and Jest do.
    fn is_each_of(&self, member: &StaticMemberExpression<'_>, roots: &[&str]) -> bool {
        if member.property.name != "each" || member.optional {
            return false;
        }
        let mut object = &member.object;
        while let Expression::StaticMemberExpression(modifier) = object {
            object = &modifier.object;
        }
        matches!(object, Expression::Identifier(root)
            if roots.contains(&root.name.as_str())
                && !self.other_runners.iter().any(|name| name.as_str() == root.name.as_str()))
    }

    fn tagged_table(&mut self, call: &CallExpression<'_>) {
        let Expression::TaggedTemplateExpression(tagged) = &call.callee else {
            return;
        };
        let Expression::StaticMemberExpression(tag) = &tagged.tag else {
            return;
        };
        if self.is_each_of(tag, &["it", "test", "describe"])
            && let Some(table) = self.table_of(tagged)
        {
            let quasi = tagged.quasi.span;
            self.edits
                .push((quasi.start as usize..quasi.end as usize, table));
        }
    }

    /// `([{ n: 49, want: false }, ..])` for the template of a tagged table,
    /// with every line break kept where it is.
    fn table_of(&self, tagged: &TaggedTemplateExpression<'_>) -> Option<String> {
        let quasis: Vec<&str> = tagged
            .quasi
            .quasis
            .iter()
            .map(|quasi| quasi.value.raw.as_str())
            .collect();
        let (header, separators) = quasis.split_first()?;
        let (tail, separators) = separators.split_last()?;
        // Vitest strips only spaces around a name, so a tab or another blank
        // stays in the row's key; `plain` refuses it.
        let (names, below) = header.trim_start().split_once('\n')?;
        let keys: Vec<&str> = names.split('|').map(|key| key.trim_matches(' ')).collect();
        if keys.len() > MAX_TABLE_COLUMNS {
            return None;
        }
        let plain = |key: &&str| {
            key.is_ascii() && oxc_syntax::identifier::is_identifier_name(key) && *key != "__proto__"
        };
        let repeated = (1..keys.len()).any(|at| keys[..at].contains(&keys[at]));
        let cells = &tagged.quasi.expressions;
        if !keys.iter().all(plain)
            || repeated
            || !below.trim().is_empty()
            || !tail.trim().is_empty()
            || !cells.len().is_multiple_of(keys.len())
        {
            return None;
        }
        let breaks = |text: &str| "\n".repeat(text.matches('\n').count());
        let between = |from: u32, to: u32| Some(breaks(self.text(Span::new(from, to))?));
        let mut table = format!("([{}", breaks(header));
        for (at, cell) in cells.iter().enumerate() {
            let column = at % keys.len();
            let last = column + 1 == keys.len();
            let separator = separators.get(at).copied().unwrap_or(tail);
            let expected = if last { "" } else { "|" };
            let row_ends = !last || at + 1 == cells.len() || separator.contains('\n');
            if separator.trim() != expected || !row_ends {
                return None;
            }
            let value = self.text(cell.span())?;
            // Line breaks inside `${ .. }` around the value.
            let opened = tagged.quasi.quasis.get(at)?.span.end;
            let closed = tagged.quasi.quasis.get(at + 1)?.span.start;
            let before = between(opened, cell.span().start)?;
            let after = between(cell.span().end, closed)?;
            let value = if matches!(cell, Expression::SequenceExpression(_)) {
                format!("({value})")
            } else {
                value.to_string()
            };
            table.push_str(if column == 0 { "{ " } else { " " });
            table.push_str(&format!("{}: {before}{value}{after}", keys[column]));
            table.push_str(if last { " }," } else { "," });
            table.push_str(&breaks(separator));
        }
        table.push_str("])");
        let lines = |text: &str| text.matches('\n').count();
        (lines(&table) == lines(self.text(tagged.quasi.span)?)).then_some(table)
    }

    /// The edits that move the table of `describe.each(table)(title, callback)`
    /// to the tests of the suite, or `None` to leave it.
    fn suite_table(&self, call: &CallExpression<'_>) -> Option<Vec<Edit>> {
        let Expression::CallExpression(each) = &call.callee else {
            return None;
        };
        let Expression::StaticMemberExpression(member) = &each.callee else {
            return None;
        };
        if !matches!(&member.object, Expression::Identifier(_))
            || !self.is_each_of(member, &["describe"])
        {
            return None;
        }
        let ([table], [_, callback]) = (each.arguments.as_slice(), call.arguments.as_slice())
        else {
            return None;
        };
        let Expression::ArrayExpression(rows) = runtime_expression(table.as_expression()?) else {
            return None;
        };
        let (params, body) = suite_callback(callback)?;
        let statements = body.as_slice();
        if params.items.is_empty() {
            return None;
        }
        let mut names = Vec::new();
        for param in &params.items {
            if param.initializer.is_some() {
                return None;
            }
            pattern_names(&param.pattern, &mut names)?;
        }
        if params.rest.is_some()
            || !rows_are_plain(rows)
            || super::table_rows::callback_writes_row(callback, |name| {
                names.iter().any(|known| known == name)
            })
        {
            return None;
        }
        // `arguments[0]` is the first row value under another name.
        let own_arguments = ["arguments".to_string()];
        let mut arguments = Named {
            names: &own_arguments,
            found: false,
        };
        arguments.visit_argument(callback);
        if arguments.found {
            return None;
        }
        let mut declared = DeclaredAgain {
            names: &names,
            found: false,
        };
        declared.visit_statements(body);
        if declared.found {
            return None;
        }
        let whole_row = |name: &str| {
            params.items.iter().any(|param| {
                matches!(&param.pattern, BindingPattern::BindingIdentifier(id) if id.name == name)
            })
        };
        let mut handed_on = HandedOn {
            names: names.iter().filter(|name| whole_row(name)).collect(),
            found: false,
        };
        if rows_hold_objects(rows) {
            handed_on.visit_argument(callback);
        }
        if handed_on.found {
            return None;
        }

        let table_text = self.one_line(rows.span)?;
        let params_text = self.one_line(params.span)?;
        let params_text = if params_text.starts_with('(') {
            params_text
        } else {
            format!("({params_text})")
        };
        let mut tests = Vec::new();
        self.suite_tests(statements, &names, &mut tests)?;
        if tests.is_empty() || tests.len() > MAX_SUITE_TESTS {
            return None;
        }
        let breaks =
            |range: Range<usize>| Some("\n".repeat(self.source.get(range)?.matches('\n').count()));
        // `describe` keeps its title and loses the table and the parameters.
        let dropped = member.object.span().end as usize..each.span.end as usize;
        let params_at = params.span.start as usize..params.span.end as usize;
        let mut edits = vec![
            (dropped.clone(), breaks(dropped)?),
            (params_at.clone(), format!("({})", breaks(params_at)?)),
        ];
        for test in tests {
            edits.push((
                test.callee_end..test.callee_end,
                format!(".each({table_text})"),
            ));
            edits.push((test.params, params_text.clone()));
        }
        Some(edits)
    }

    /// The plain tests of a suite body that name a row value. `None` when
    /// another statement names one.
    fn suite_tests(
        &self,
        statements: &[Statement<'_>],
        names: &[String],
        tests: &mut Vec<SuiteTest>,
    ) -> Option<()> {
        for statement in statements {
            match self.suite_member(statement) {
                // A test that names no row value runs alike for every row.
                Some(SuiteMember::Test(test)) => {
                    if names_any(statement, names) {
                        tests.push(test);
                    }
                }
                Some(SuiteMember::Suite(inner)) => self.suite_tests(inner, names, tests)?,
                None if never_runs(statement) => {}
                None if names_any(statement, names) => return None,
                None => {}
            }
        }
        Some(())
    }

    /// `it("..", () => ..)` or `describe("..", () => { .. })`.
    fn suite_member<'b, 'a>(&self, statement: &'b Statement<'a>) -> Option<SuiteMember<'b, 'a>> {
        let Statement::ExpressionStatement(statement) = statement else {
            return None;
        };
        let Expression::CallExpression(call) = &statement.expression else {
            return None;
        };
        let Expression::Identifier(root) = &call.callee else {
            return None;
        };
        let [Argument::StringLiteral(_), callback, rest @ ..] = call.arguments.as_slice() else {
            return None;
        };
        if self
            .other_runners
            .iter()
            .any(|name| name.as_str() == root.name.as_str())
            || !matches!(rest, [] | [Argument::NumericLiteral(_)])
        {
            return None;
        }
        match root.name.as_str() {
            "describe" => {
                let (params, inner) = suite_callback(callback)?;
                (params.items.is_empty() && params.rest.is_none())
                    .then_some(SuiteMember::Suite(inner.as_slice()))
            }
            "it" | "test" => {
                let params = match callback {
                    Argument::ArrowFunctionExpression(arrow) => &arrow.params,
                    Argument::FunctionExpression(function) if !function.generator => {
                        &function.params
                    }
                    _ => return None,
                };
                // `()` alone: a parameter is the test context.
                let at = params.span.start as usize..params.span.end as usize;
                let text: String = self.source.get(at.clone())?.split(' ').collect();
                (text == "()").then_some(SuiteMember::Test(SuiteTest {
                    callee_end: root.span.end as usize,
                    params: at,
                }))
            }
            _ => None,
        }
    }
}

/// `it.skip("..", ..)` and its siblings: the callback is not run.
fn never_runs(statement: &Statement<'_>) -> bool {
    let Statement::ExpressionStatement(statement) = statement else {
        return false;
    };
    let Expression::CallExpression(call) = &statement.expression else {
        return false;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return false;
    };
    matches!(member.property.name.as_str(), "skip" | "todo")
        && matches!(&member.object, Expression::Identifier(root)
            if matches!(root.name.as_str(), "it" | "test"))
        && matches!(call.arguments.first(), Some(Argument::StringLiteral(_)))
}

/// Whether `statement` names one of `names`.
fn names_any(statement: &Statement<'_>, names: &[String]) -> bool {
    let mut named = Named {
        names,
        found: false,
    };
    named.visit_statement(statement);
    named.found
}

enum SuiteMember<'b, 'a> {
    Test(SuiteTest),
    Suite(&'b [Statement<'a>]),
}

struct SuiteTest {
    callee_end: usize,
    params: Range<usize>,
}

/// The parameters and statements of a synchronous suite callback with a block
/// body.
fn suite_callback<'c, 'a>(
    callback: &'c Argument<'a>,
) -> Option<(&'c FormalParameters<'a>, &'c ArenaVec<'a, Statement<'a>>)> {
    match callback {
        Argument::ArrowFunctionExpression(arrow) if !arrow.r#async && !arrow.expression => {
            Some((&arrow.params, &arrow.body.statements))
        }
        Argument::FunctionExpression(function) if !function.r#async && !function.generator => {
            Some((&function.params, &function.body.as_ref()?.statements))
        }
        _ => None,
    }
}

/// The names a parameter binds: itself, or the plain keys of an object
/// pattern.
fn pattern_names(pattern: &BindingPattern<'_>, names: &mut Vec<String>) -> Option<()> {
    match pattern {
        BindingPattern::BindingIdentifier(id) => names.push(id.name.to_string()),
        BindingPattern::ObjectPattern(object) if object.rest.is_none() => {
            for property in &object.properties {
                let BindingPattern::BindingIdentifier(id) = &property.value else {
                    return None;
                };
                names.push(id.name.to_string());
            }
        }
        _ => return None,
    }
    Some(())
}

/// Whether every row is a plain literal, or an array or object of them: values
/// no test can change for the next one.
fn rows_are_plain(rows: &ArrayExpression<'_>) -> bool {
    let plain = |cell: &Expression<'_>| super::table_rows::is_literal_cell(cell);
    !rows.elements.is_empty()
        && rows.elements.iter().all(|row| {
            row.as_expression()
                .map(runtime_expression)
                .is_some_and(|row| match row {
                    Expression::ArrayExpression(cells) => cells
                        .elements
                        .iter()
                        .all(|cell| cell.as_expression().is_some_and(plain)),
                    Expression::ObjectExpression(object) => object.properties.iter().all(|cell| {
                        matches!(cell, ObjectPropertyKind::ObjectProperty(cell)
                            if !cell.computed && !cell.method && plain(&cell.value))
                    }),
                    row => plain(row),
                })
        })
}

fn rows_hold_objects(rows: &ArrayExpression<'_>) -> bool {
    rows.elements.iter().any(|row| {
        row.as_expression()
            .map(runtime_expression)
            .is_some_and(|row| matches!(row, Expression::ObjectExpression(_)))
    })
}

/// Finds a use of one of `names`.
struct Named<'n> {
    names: &'n [String],
    found: bool,
}

impl<'a> Visit<'a> for Named<'_> {
    fn visit_identifier_reference(&mut self, reference: &IdentifierReference<'a>) {
        self.found |= self
            .names
            .iter()
            .any(|name| name.as_str() == reference.name.as_str());
    }
}

/// Finds a declaration that spells one of `names`.
struct DeclaredAgain<'n> {
    names: &'n [String],
    found: bool,
}

impl<'a> Visit<'a> for DeclaredAgain<'_> {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.found |= self
            .names
            .iter()
            .any(|name| name.as_str() == id.name.as_str());
    }
}

/// Finds a use of a row object other than reading one of its fields.
struct HandedOn<'n> {
    names: Vec<&'n String>,
    found: bool,
}

impl<'a> Visit<'a> for HandedOn<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // `row.valueOf()` is the row object again.
        if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
            && let Expression::Identifier(object) = &member.object
        {
            self.visit_identifier_reference(object);
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if !matches!(&member.object, Expression::Identifier(_)) {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_identifier_reference(&mut self, reference: &IdentifierReference<'a>) {
        self.found |= self
            .names
            .iter()
            .any(|name| name.as_str() == reference.name.as_str());
    }
}

#[cfg(test)]
mod tests;
