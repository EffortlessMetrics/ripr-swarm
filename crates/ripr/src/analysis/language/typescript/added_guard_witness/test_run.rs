//! Whether an assertion runs, and has to hold, whenever its test runs
//! (#12459).
//!
//! `if (process.env.CI) { expect(..) }`, an assertion after an early `return`
//! and one in a callback nobody calls can pass on every version, so none of
//! them can show that the added guard is noticed.

use super::exits::{Known, binds_undefined, constant, parts};
use super::*;
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, CallExpression, Function, FunctionBody, ObjectPropertyKind,
    Program,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// Where an assertion stands in its test.
pub(super) struct Place {
    /// The registration call, `test("name", () => { .. })`, as written.
    pub(super) test: String,
    /// The line of the assertion, counted from the first line of `test`.
    pub(super) row: usize,
    pub(super) matcher: String,
    /// The assertion was read once per row of a table, so a `for..of` around
    /// it is known to run.
    pub(super) from_table: bool,
}

impl Place {
    pub(super) fn of(test: &TypeScriptTest, assertion: &TypeScriptAssertion) -> Option<Self> {
        Some(Self {
            test: test.body_text.clone(),
            row: assertion.line.checked_sub(test.line)?,
            matcher: assertion.matcher.clone(),
            from_table: assertion.observed_start.is_none(),
        })
    }

    pub(super) fn always_runs(&self, file: &Path, allocator: &Allocator) -> bool {
        let read = |program: &Program<'_>, registration: &CallExpression<'_>, source: &str| {
            let body = callback(registration, source)?;
            // `c.skip()`, `({ skip }) => skip()`, `const leave = c.skip`.
            let code = ts_mask_literals_and_comments(source);
            if words(&code).any(|word| word == "skip") || binds_undefined(program) {
                return None;
            }
            Some(
                (self.from_table || has_a_case(registration))
                    && self.runs_in(&body.statements, source),
            )
        };
        self.with_registration(file, allocator, read) == Some(true)
    }

    /// The literal that the test's own constant `name` holds.
    pub(super) fn constant(&self, name: &str, file: &Path, allocator: &Allocator) -> Option<Known> {
        self.with_registration(file, allocator, |program, registration, source| {
            constant(program, &callback(registration, source)?.statements, name)
        })
    }

    fn with_registration<T>(
        &self,
        file: &Path,
        allocator: &Allocator,
        read: impl FnOnce(&Program<'_>, &CallExpression<'_>, &str) -> Option<T>,
    ) -> Option<T> {
        let source: &str = allocator.alloc_str(&self.test);
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || parsed.panicked {
            return None;
        }
        let [Statement::ExpressionStatement(only)] = parsed.program.body.as_slice() else {
            return None;
        };
        let Expression::CallExpression(registration) = &only.expression else {
            return None;
        };
        read(&parsed.program, registration, source)
    }

    /// Whether the assertion is a statement of `statements`, with no way out
    /// of the test before it.
    fn runs_in(&self, statements: &[Statement<'_>], source: &str) -> bool {
        // Several statements can share the line; the extractor does not say
        // which one holds the assertion, so each has to qualify.
        let may_hold = |statement: &Statement<'_>| {
            let span = statement.span();
            (row(source, span.start)..=row(source, span.end)).contains(&self.row)
                && span.source_text(source).contains(&self.matcher)
        };
        let Some(last) = statements.iter().rposition(may_hold) else {
            return false;
        };
        let (before, from) = statements.split_at(last);
        !before.iter().any(may_leave)
            && before
                .iter()
                .chain(from.first())
                .filter(|statement| may_hold(statement))
                .all(|statement| self.runs_as(statement, source))
    }

    fn runs_as(&self, statement: &Statement<'_>, source: &str) -> bool {
        match statement {
            Statement::ExpressionStatement(statement) => is_plain_assertion(&statement.expression),
            Statement::ReturnStatement(ret) => {
                ret.argument.as_ref().is_some_and(is_plain_assertion)
            }
            Statement::BlockStatement(block) => self.runs_in(&block.body, source),
            Statement::ForOfStatement(rows) if self.from_table => match &rows.body {
                Statement::BlockStatement(block) => self.runs_in(&block.body, source),
                body => self.runs_in(std::slice::from_ref(body), source),
            },
            _ => false,
        }
    }
}

fn words(code: &str) -> impl Iterator<Item = &str> {
    code.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
}

/// Whether the registration surely makes a test: `test.each(rows)` makes none
/// when `rows` is empty.
fn has_a_case(registration: &CallExpression<'_>) -> bool {
    match &registration.callee {
        Expression::CallExpression(table) => matches!(
            table.arguments.first(),
            Some(Argument::ArrayExpression(rows))
                if rows.elements.iter().any(|row| !row.is_spread())
        ),
        _ => true,
    }
}

fn row(source: &str, offset: u32) -> usize {
    let before = source.get(..offset as usize).unwrap_or_default();
    before.matches('\n').count()
}

/// The callback of a test that has to pass: no `test.fails`, no `skip` and no
/// option that says so.
fn callback<'b, 'a>(
    registration: &'b CallExpression<'a>,
    source: &str,
) -> Option<&'b FunctionBody<'a>> {
    let callee = ts_mask_literals_and_comments(registration.callee.span().source_text(source));
    let turned_off = |word: &str| {
        [
            "fail", "fails", "failing", "skip", "skipIf", "runIf", "todo",
        ]
        .contains(&word)
    };
    if words(&callee).any(turned_off) {
        return None;
    }
    let mut body = None;
    for argument in &registration.arguments {
        match argument {
            Argument::ArrowFunctionExpression(arrow) => body = Some(&*arrow.body),
            Argument::FunctionExpression(function) if !function.generator => {
                body = function.body.as_deref();
            }
            Argument::ObjectExpression(options) => {
                let keeps_running = options.properties.iter().all(|option| {
                    matches!(option, ObjectPropertyKind::ObjectProperty(option)
                    if option.key.static_name().is_some_and(|name| {
                        ["timeout", "retry", "repeats", "concurrent", "sequential"]
                            .contains(&name.as_ref())
                    }))
                });
                if !keeps_running {
                    return None;
                }
            }
            _ => {}
        }
    }
    body
}

/// Whether running `statement` can end the test: a `return`, a `throw`, or a
/// call such as `ctx.skip()`.
fn may_leave(statement: &Statement<'_>) -> bool {
    fn exits(statement: &Statement<'_>) -> bool {
        match statement {
            Statement::ReturnStatement(_)
            | Statement::ThrowStatement(_)
            | Statement::BreakStatement(_)
            | Statement::ContinueStatement(_) => true,
            Statement::BlockStatement(block) => block.body.iter().any(exits),
            Statement::IfStatement(branch) => {
                exits(&branch.consequent) || branch.alternate.as_ref().is_some_and(exits)
            }
            other => parts(other).into_iter().flatten().any(exits),
        }
    }
    struct Skips(bool);
    impl<'a> Visit<'a> for Skips {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let name = match &call.callee {
                Expression::Identifier(name) => name.name.as_str(),
                Expression::StaticMemberExpression(member) => member.property.name.as_str(),
                Expression::ComputedMemberExpression(member) => match &member.expression {
                    Expression::StringLiteral(name) => name.value.as_str(),
                    _ => "",
                },
                _ => "",
            };
            self.0 |= [
                "skip", "skipIf", "exit", "end", "todo", "pending", "fixme", "fail",
            ]
            .contains(&name);
            walk::walk_call_expression(self, call);
        }
    }
    let mut skips = Skips(false);
    skips.visit_statement(statement);
    skips.0 || exits(statement)
}

/// Whether the expression is the assertion's own call chain: not one operand
/// of `&&`, and not a call that takes the assertion in a callback.
fn is_plain_assertion(expression: &Expression<'_>) -> bool {
    struct Functions(bool);
    impl<'a> Visit<'a> for Functions {
        fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {
            self.0 = true;
        }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {
            self.0 = true;
        }
    }
    let expression = match expression.without_parentheses() {
        Expression::AwaitExpression(awaited) => awaited.argument.without_parentheses(),
        other => other,
    };
    let mut functions = Functions(false);
    functions.visit_expression(expression);
    matches!(expression, Expression::CallExpression(_)) && !functions.0
}
