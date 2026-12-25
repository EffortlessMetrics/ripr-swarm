//! Finds an assertion that passes on one version of the owner and fails on
//! the other (#21049).
//!
//! `expect(f(" a ")).toBe("a")` for a changed line that reads
//! `const text = value.trim();`: no argument of the call stands next to the
//! changed comparison, so the text readers cannot tie the assertion to it.
//! Running both versions on the call can: they give `"a"` and `" a "`, and the
//! assertion states `"a"`.
//!
//! The stated value has to be one of the two results. That checks the reader
//! against the author of the test, so a wrong reading of the owner has to
//! agree with an independent statement before it can grant anything. The
//! assertion also has to run whenever its test runs. An assertion that cannot
//! be read is passed over; it says nothing about the others.

use super::*;
use oxc_ast_visit::{Visit, walk};

/// One exact assertion with a written-down expected value.
#[derive(Clone)]
pub(in crate::analysis::language::typescript) struct Pin {
    pub(in crate::analysis::language::typescript) observed: Observed,
    /// The expected side as written.
    pub(in crate::analysis::language::typescript) expected: String,
    /// The one-based line of the assertion.
    pub(in crate::analysis::language::typescript) line: usize,
}

/// The exact assertions of one test file. `file.observed` stays empty.
#[derive(Clone)]
pub(in crate::analysis::language::typescript) struct PinnedFile {
    pub(in crate::analysis::language::typescript) file: ObservingFile,
    pub(in crate::analysis::language::typescript) pins: Vec<Pin>,
}

/// An assertion only one version passes.
#[derive(Debug, PartialEq)]
pub(in crate::analysis::language::typescript) struct Witness {
    pub(in crate::analysis::language::typescript) path: PathBuf,
    pub(in crate::analysis::language::typescript) line: usize,
    /// What it observes on each version, when that can be written briefly.
    pub(in crate::analysis::language::typescript) results: Option<(String, String)>,
    /// Built-in globals the reading used; the caller checks that no test
    /// file replaces one.
    pub(in crate::analysis::language::typescript) globals: BTreeSet<&'static str>,
}

/// Calls that register a test or a suite, by their root name.
const REGISTRATIONS: [&str; 6] = ["describe", "suite", "context", "it", "test", "specify"];
/// Modifiers after which the callback still runs, and has to pass.
const RUNNING_MODIFIERS: [&str; 7] = [
    "only",
    "concurrent",
    "sequential",
    "serial",
    "parallel",
    "each",
    "shuffle",
];
/// Options that leave it so. `{ skip: true }` and `{ fails: true }` do not.
const RUNNING_OPTIONS: [&str; 5] = ["timeout", "retry", "repeats", "concurrent", "sequential"];

pub(in crate::analysis::language::typescript) fn change_is_witnessed(
    owner: OwnerVersions,
    files: Vec<PinnedFile>,
    loops: bool,
) -> Option<Witness> {
    if owner.new_source.len() > MAX_SOURCE || files.is_empty() {
        return None;
    }
    let path = owner.file.clone();
    let source = owner.new_source.clone();
    parse_on_worker(&path, &source, move |path, _, allocator| {
        budget::start();
        let module = parsed(path, &owner.new_source, allocator)?;
        if facts::may_replace_builtins(&owner.new_source, &module.body) {
            return None;
        }
        let entry = owner.entry.as_deref();
        let read = |source: &str, line: &Range<u32>| {
            Version::read(path, source, &owner.name, entry, line, allocator)
        };
        let mut old = read(&owner.old_source, &owner.old_line)?;
        let mut new = read(&owner.new_source, &owner.new_line)?;
        let mut left = MAX_ASSERTIONS;
        for PinnedFile { file, pins } in &files {
            if file.source.len() > MAX_SOURCE {
                continue;
            }
            let Some(test) =
                test_scope::TestFile::read(file, entry.unwrap_or(&owner.name), allocator)
            else {
                continue;
            };
            if facts::may_replace_builtins(&file.source, test.statements()) {
                return None;
            }
            for pin in pins {
                if left == 0 {
                    return None;
                }
                left -= 1;
                if let Some(results) = separated(pin, &test, &mut old, &mut new, loops, allocator)
                    // A comparison that ran out of budget has no answer.
                    && budget::is_left()
                    && new.keeps_shared()
                    && old.keeps_shared()
                    && test.leaves_alone(&new.run.test_shared).is_some()
                    && test.leaves_alone(&old.run.test_shared).is_some()
                {
                    return Some(Witness {
                        path: file.path.clone(),
                        line: pin.line,
                        results: results.0.zip(results.1),
                        globals: old.run.globals.union(&new.run.globals).copied().collect(),
                    });
                }
            }
        }
        None
    })
    .ok()
    .flatten()
}

type Shown = (Option<String>, Option<String>);

/// Both results in short form, when `pin` states exactly one of them.
fn separated<'a>(
    pin: &Pin,
    test: &test_scope::TestFile<'a>,
    old: &mut Version<'a>,
    new: &mut Version<'a>,
    loops: bool,
    allocator: &'a Allocator,
) -> Option<Shown> {
    if !test.runs_with_its_test(pin) {
        return None;
    }
    let value = |version: &mut Version<'a>| {
        version.run.looped = false;
        let value = test.value(&pin.observed, version, allocator)?;
        (loops || !version.run.looped).then_some(value)
    };
    let before = value(old)?;
    let after = value(new)?;
    if before.has_identity() && !pin.observed.by_content || !differs(&before, &after) {
        return None;
    }
    let stated = stated(pin, allocator)?;
    (stated.same(&before) || stated.same(&after)).then(|| (before.written(), after.written()))
}

/// The expected side, read with no name in scope.
fn stated<'a>(pin: &Pin, allocator: &'a Allocator) -> Option<Value<'a>> {
    let expected = parsed(
        Path::new("expected.ts"),
        &format!("({});", pin.expected.trim()),
        allocator,
    )?;
    let [Statement::ExpressionStatement(expected)] = expected.body.as_slice() else {
        return None;
    };
    let mut run = Run::new();
    let frame = run.frame(None, true, Vec::new());
    let value = run.value(&expected.expression, frame)?;
    // A built-in may be replaced in the test file.
    run.globals.is_empty().then_some(value)
}

/// Whether every equality matcher tells `a` from `b`. Zeros of either sign, a
/// missing member beside an `undefined` one, and the order of members are
/// left out, because some matchers do not see them.
fn differs(a: &Value<'_>, b: &Value<'_>) -> bool {
    match (a, b) {
        (Value::Num(a), Value::Num(b)) => a
            .partial_cmp(b)
            .map_or(!(a.is_nan() && b.is_nan()), std::cmp::Ordering::is_ne),
        (Value::Bool(a), Value::Bool(b)) => a != b,
        (Value::Str(a), Value::Str(b)) => a != b,
        (Value::Arr(a), Value::Arr(b)) => {
            a.len() != b.len() || a.iter().zip(b.iter()).any(|(a, b)| differs(a, b))
        }
        (Value::Obj(a), Value::Obj(b)) => {
            let missing = |of: &[(String, Value<'_>)], in_other: &[(String, Value<'_>)]| {
                of.iter().any(|(name, value)| {
                    !matches!(value, Value::Undefined)
                        && match in_other.iter().find(|(known, _)| known == name) {
                            Some((_, other)) => differs(value, other),
                            None => true,
                        }
                })
            };
            missing(a, b) || missing(b, a)
        }
        // A loose matcher can take one kind for another, `null` for
        // `undefined` above all; only a clear pair of kinds counts.
        (Value::Undefined | Value::Null, other) | (other, Value::Undefined | Value::Null) => {
            matches!(
                other,
                Value::Bool(_) | Value::Num(_) | Value::Str(_) | Value::Arr(_) | Value::Obj(_)
            )
        }
        _ => false,
    }
}

impl<'a> test_scope::TestFile<'a> {
    /// Whether the assertion is a statement of its test's callback, or of a
    /// plain block in it, with no way out of the callback before it.
    fn runs_with_its_test(&self, pin: &Pin) -> bool {
        // A table row's text stands nowhere in the file, so its assertion is
        // found by its line; the row itself shows that the table is not empty.
        match pin.observed.start {
            Some(start) => runs(self.statements(), start, false),
            None => self
                .line_start(pin.line)
                .is_some_and(|start| runs(self.statements(), start, true)),
        }
    }
}

fn runs(statements: &[Statement<'_>], at: u32, from_table: bool) -> bool {
    let Some(position) = statements
        .iter()
        .position(|statement| test_scope::holds(statement.span(), at))
    else {
        return false;
    };
    let (before, from) = statements.split_at(position);
    if before.iter().any(leaves) {
        return false;
    }
    match from.first() {
        Some(Statement::ExpressionStatement(only)) => runs_in(&only.expression, at, from_table),
        Some(Statement::BlockStatement(block)) => runs(&block.body, at, from_table),
        Some(Statement::ForOfStatement(each)) if from_table => match &each.body {
            Statement::BlockStatement(block) => runs(&block.body, at, from_table),
            _ => false,
        },
        _ => false,
    }
}

/// Follows a registration call into its callback; any other expression that
/// holds the assertion has to be the assertion's own chain.
fn runs_in(expression: &Expression<'_>, at: u32, from_table: bool) -> bool {
    let expression = match expression {
        Expression::AwaitExpression(awaited) => &awaited.argument,
        other => other,
    };
    let Expression::CallExpression(call) = expression else {
        return false;
    };
    let callback = call.arguments.iter().find_map(|argument| {
        let body = match argument {
            Argument::ArrowFunctionExpression(arrow) => &arrow.body,
            Argument::FunctionExpression(function) if !function.generator => {
                function.body.as_ref()?
            }
            _ => return None,
        };
        test_scope::holds(body.span, at).then_some(body)
    });
    match callback {
        Some(body) => {
            (registers(&call.callee) && call.arguments.iter().skip(1).all(keeps_it_running)
                || from_table && walks_a_table(&call.callee))
                && runs(&body.statements, at, from_table)
        }
        None => !registers(&call.callee) && !holds_a_function(call, at),
    }
}

/// Whether `callee` is `it`, `test.each(rows)`, `describe.only` and the like.
fn registers(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(name) => REGISTRATIONS.contains(&name.name.as_str()),
        Expression::StaticMemberExpression(member) => {
            RUNNING_MODIFIERS.contains(&member.property.name.as_str()) && registers(&member.object)
        }
        Expression::CallExpression(call) => registers(&call.callee),
        Expression::TaggedTemplateExpression(tagged) => registers(&tagged.tag),
        _ => false,
    }
}

/// Whether `argument`, after the title of a registration, is no option that
/// turns the test off or its result around.
fn keeps_it_running(argument: &Argument<'_>) -> bool {
    match argument {
        Argument::StringLiteral(_)
        | Argument::TemplateLiteral(_)
        | Argument::NumericLiteral(_)
        | Argument::ArrowFunctionExpression(_)
        | Argument::FunctionExpression(_) => true,
        Argument::ObjectExpression(options) => options.properties.iter().all(|option| {
            matches!(option, ObjectPropertyKind::ObjectProperty(option)
            if option.key.static_name().is_some_and(|name| {
                RUNNING_OPTIONS.contains(&name.as_ref())
            }))
        }),
        _ => false,
    }
}

/// Whether `callee` is `rows.forEach`.
fn walks_a_table(callee: &Expression<'_>) -> bool {
    callee
        .as_member_expression()
        .and_then(MemberExpression::static_property_name)
        == Some("forEach")
}

/// Whether running `statement` can end the callback around it.
fn leaves(statement: &Statement<'_>) -> bool {
    let mut exits = Exits(false);
    exits.visit_statement(statement);
    exits.0
}

struct Exits(bool);

impl<'a> Visit<'a> for Exits {
    fn visit_return_statement(&mut self, _: &ReturnStatement<'a>) {
        self.0 = true;
    }
    fn visit_throw_statement(&mut self, _: &ThrowStatement<'a>) {
        self.0 = true;
    }
    fn visit_break_statement(&mut self, _: &BreakStatement<'a>) {
        self.0 = true;
    }
    fn visit_continue_statement(&mut self, _: &ContinueStatement<'a>) {
        self.0 = true;
    }
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // `this.skip()`, `ctx.skip()`, `process.exit()`, `t.end()`.
        if matches!(
            member.property.name.as_str(),
            "skip" | "skipIf" | "exit" | "end" | "todo" | "pending"
        ) {
            self.0 = true;
        }
        walk::walk_static_member_expression(self, member);
    }
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        if matches!(name.name.as_str(), "pending" | "skip") {
            self.0 = true;
        }
    }
    // A function written here runs elsewhere, or not at all.
    fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
}

/// Whether the assertion at `at` sits inside a function in `call`.
fn holds_a_function(call: &CallExpression<'_>, at: u32) -> bool {
    struct Inside {
        at: u32,
        found: bool,
    }
    impl<'a> Visit<'a> for Inside {
        fn visit_function(&mut self, function: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
            self.found |= test_scope::holds(function.span, self.at);
        }
        fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
            self.found |= test_scope::holds(arrow.span, self.at);
        }
    }
    let mut inside = Inside { at, found: false };
    inside.visit_call_expression(call);
    inside.found
}
