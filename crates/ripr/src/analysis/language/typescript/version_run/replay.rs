//! Runs a test up to its assertion, for an owner that is a class.
//!
//! What `account.balance` is depends on every statement before it, so the
//! reader takes the hooks of the enclosing suites in order, then the
//! statements of the test, and only then the assertion. One of them it cannot
//! read ends the reading. State that outlives a test is not followed: a name
//! of the file or a suite counts only once a `beforeEach` of this test has
//! assigned it.

use super::*;
use interpreter::Thrown;
use oxc_ast_visit::{Visit, walk};
use test_scope::{TestFile, holds, unread};
use witness::registers;

/// Hooks that run outside the test, and so cannot give a name its value here.
const OTHER_HOOKS: [&str; 7] = [
    "afterEach",
    "beforeAll",
    "afterAll",
    "before",
    "after",
    "suiteSetup",
    "suiteTeardown",
];

/// One version's run of a whole test.
pub(super) struct Through<'a> {
    read: ReadThrough,
    given: Vec<Given<'a>>,
}

/// What one statement of a test hands its assertion, both sides of it.
#[derive(Default)]
struct Given<'a> {
    values: Vec<Value<'a>>,
    /// What the callback it was given threw, if anything.
    called: Option<Option<Thrown<'a>>>,
    by_content: bool,
}

impl<'a> Given<'a> {
    fn alike(&self, other: &Given<'a>) -> bool {
        let threw_alike = match (&self.called, &other.called) {
            (None, None) | (Some(None), Some(None)) => true,
            (Some(Some(a)), Some(Some(b))) => {
                a.class == b.class && a.message.is_some() && a.message == b.message
            }
            _ => false,
        };
        threw_alike
            && self.values.len() == other.values.len()
            && self.values.iter().zip(&other.values).all(|(a, b)| {
                a.same(b) && (self.by_content || !a.has_identity()) && !a.holds_function()
            })
    }
}

/// Matchers that look at what an array or object holds.
const CONTENT_MATCHERS: [&str; 5] = [
    "toEqual",
    "toStrictEqual",
    "toMatchObject",
    "toHaveLength",
    "toContainEqual",
];

/// A test whose hooks have run, right before its first statement.
struct Entered<'a> {
    inside: usize,
    body: &'a [Statement<'a>],
    /// Its call, and the hooks that ran.
    spans: Vec<Range<usize>>,
    /// The statements of the file and of each suite around it.
    around: Vec<&'a [Statement<'a>]>,
}

/// The parts of a test file that ran from start to end, so that nothing in
/// them can notice more than the assertions ripr judges.
#[derive(Default)]
pub(crate) struct ReadThrough {
    pub(crate) spans: Vec<Range<usize>>,
    /// The tests and hooks among them.
    ran: Vec<Range<usize>>,
    /// Names around the tests that can hold an object between them.
    pub(crate) shared: BTreeSet<String>,
}

impl ReadThrough {
    pub(super) fn covers(&self, at: u32) -> bool {
        self.spans.iter().any(|span| span.contains(&(at as usize)))
    }

    /// Whether `at` stands in a test or hook that ran.
    pub(super) fn runs(&self, at: u32) -> bool {
        self.ran.iter().any(|span| span.contains(&(at as usize)))
    }

    /// Adds a test that ran through on both versions with every `expect` given
    /// the same.
    pub(super) fn add<'a>(&mut self, old: Option<Through<'a>>, new: Option<Through<'a>>) {
        let (Some(old), Some(new)) = (old, new) else {
            return;
        };
        let alike = old.given.len() == new.given.len()
            && old.given.iter().zip(&new.given).all(|(a, b)| a.alike(b));
        if alike {
            self.spans.extend(old.read.spans);
            self.ran.extend(old.read.ran);
            self.shared.extend(old.read.shared);
        }
    }
}

pub(super) fn range(span: oxc_span::Span) -> Range<usize> {
    span.start as usize..span.end as usize
}

impl<'a> TestFile<'a> {
    /// The frame in which the assertion at `at` runs, after everything before
    /// it did.
    pub(super) fn replayed(&self, at: u32, version: &mut Version<'a>) -> Option<usize> {
        let entered = self.entered(at, version)?;
        for statement in entered.body {
            if holds(statement.span(), at) {
                return Some(entered.inside);
            }
            run_before(statement, entered.inside, version)?;
        }
        None
    }

    /// Runs the test around `at` to its end and keeps what each `expect` in it
    /// is given.
    pub(super) fn read_through(&self, at: u32, version: &mut Version<'a>) -> Option<Through<'a>> {
        version.run.made = 0;
        let entered = self.entered(at, version)?;
        let mut given = Vec::new();
        for statement in entered.body {
            given.push(run_before(statement, entered.inside, version)?);
        }
        let mut through = ReadThrough {
            ran: entered.spans.clone(),
            spans: entered.spans,
            shared: BTreeSet::new(),
        };
        let declarators = entered
            .around
            .iter()
            .flat_map(|statements| statements.iter())
            .filter_map(|statement| match statement {
                Statement::VariableDeclaration(variables) => Some(&variables.declarations),
                _ => None,
            })
            .flatten();
        for declarator in declarators {
            let value = declarator.init.as_ref();
            let mut head = range(declarator.span);
            if let Some(value) = value {
                head.end = value.span().start as usize;
            }
            through.spans.push(head);
            // `let kept = 0;` can carry a result from one test to the next.
            if !declarator.kind.is_const() || !value.is_some_and(Expression::is_literal) {
                let names = declarator.id.get_binding_identifiers();
                let names = names.iter().map(|name| name.name.to_string());
                through.shared.extend(names);
            }
        }
        let mut types = Types::default();
        types.visit_program(self.program());
        through.spans.extend(types.0);
        Some(Through {
            read: through,
            given,
        })
    }

    /// Where the tests of the file stand that name one of `names`.
    pub(super) fn tests_naming(&self, names: &BTreeSet<String>) -> Vec<u32> {
        let mut found = Vec::new();
        let mut inside = vec![self.statements()];
        while let Some(statements) = inside.pop() {
            for call in statements.iter().filter_map(called) {
                if !registers(&call.callee, true) {
                    continue;
                }
                let body = call.arguments.iter().find_map(|argument| match argument {
                    Argument::ArrowFunctionExpression(arrow) => Some(&*arrow.body),
                    Argument::FunctionExpression(function) => function.body.as_deref(),
                    _ => None,
                });
                let Some(body) = body else {
                    continue;
                };
                if is_suite(&call.callee) {
                    inside.push(&body.statements);
                } else {
                    let mut named = Named {
                        names,
                        found: false,
                    };
                    named.visit_function_body(body);
                    found.extend(named.found.then_some(body.span.start));
                }
            }
        }
        found
    }

    /// Runs what comes before the first statement of the test around `at`.
    fn entered(&self, at: u32, version: &mut Version<'a>) -> Option<Entered<'a>> {
        // Tests that run side by side share what the hooks assign.
        if self.source().contains("concurrent") {
            return None;
        }
        let mut statements = self.statements();
        let mut around = Vec::new();
        let mut outer = None;
        let mut hooks = Vec::new();
        loop {
            let position = statements
                .iter()
                .position(|statement| holds(statement.span(), at))?;
            around.push(statements);
            let mut names = self.outer_names(statements);
            if outer.is_none() {
                names.splice(0..0, self.own_builtins());
                names.extend(self.owner_names(version)?);
            }
            let frame = version.run.frame(outer, true, names);
            if outer.is_none() {
                // What the test makes and calls opens its frames after this.
                version.run.test_frames = frame..usize::MAX;
            }
            for (other, statement) in statements.iter().enumerate() {
                if other != position
                    && let Some(hook) = hook_of(statement)?
                {
                    hooks.push((hook, frame));
                }
            }
            let call = called(statements.get(position)?)?;
            if !registers(&call.callee, true) {
                return None;
            }
            let (params, body) = call.arguments.iter().find_map(|argument| {
                let (params, body) = match argument {
                    Argument::ArrowFunctionExpression(arrow) => (&arrow.params, &arrow.body),
                    Argument::FunctionExpression(function) => {
                        (&function.params, function.body.as_ref()?)
                    }
                    _ => return None,
                };
                holds(body.span, at).then_some((params, body))
            })?;
            if is_suite(&call.callee) {
                outer = Some(frame);
                statements = &body.statements;
                continue;
            }
            let mut spans = vec![range(call.span)];
            for (hook, frame) in hooks {
                spans.push(range(hook.span()));
                let hook = version.run.value(hook, frame)?;
                version.run.call(&hook, Vec::new())?;
            }
            let names = params
                .items
                .iter()
                .flat_map(|parameter| unread(&parameter.pattern))
                .collect();
            let given = version.run.frame(Some(frame), true, names);
            let inside = version.run.frame(Some(given), false, Vec::new());
            version.run.open(&body.statements, inside)?;
            return Some(Entered {
                inside,
                body: &body.statements,
                spans,
                around,
            });
        }
    }

    /// The names of the file or a suite. A `let` that something assigns has
    /// no value until a hook of this test gives it one.
    fn outer_names(&self, statements: &'a [Statement<'a>]) -> Vec<(&'a str, Binding<'a>)> {
        let mut names = self.names(statements);
        for statement in statements {
            let Statement::VariableDeclaration(variables) = statement else {
                continue;
            };
            if variables.kind != VariableDeclarationKind::Let {
                continue;
            }
            for name in variables
                .declarations
                .iter()
                .flat_map(|declarator| declarator.id.get_binding_identifiers())
            {
                let slot = (name.name.as_str(), Binding::Slot(None));
                match names.iter_mut().find(|(known, _)| *known == slot.0) {
                    Some(known) => *known = slot,
                    None => names.push(slot),
                }
            }
        }
        names
    }
}

fn called<'a>(statement: &'a Statement<'a>) -> Option<&'a CallExpression<'a>> {
    match statement {
        Statement::ExpressionStatement(only) => match &only.expression {
            Expression::CallExpression(call) => Some(call),
            _ => None,
        },
        _ => None,
    }
}

/// The name a call starts from: `vi` in `vi.useFakeTimers()`.
fn root_name<'a>(callee: &'a Expression<'a>) -> Option<&'a str> {
    match callee {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::CallExpression(call) => root_name(&call.callee),
        Expression::TaggedTemplateExpression(tagged) => root_name(&tagged.tag),
        other => root_name(other.as_member_expression()?.object()),
    }
}

fn is_suite(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(name) => {
            matches!(name.name.as_str(), "describe" | "suite" | "context")
        }
        Expression::CallExpression(call) => is_suite(&call.callee),
        Expression::TaggedTemplateExpression(tagged) => is_suite(&tagged.tag),
        other => other
            .as_member_expression()
            .is_some_and(|member| is_suite(member.object())),
    }
}

/// The callback of a `beforeEach` beside the test, if `statement` is one. The
/// outer `None` is a statement that may do something to the test unseen.
fn hook_of<'a>(statement: &'a Statement<'a>) -> Option<Option<&'a Expression<'a>>> {
    match statement {
        Statement::ExpressionStatement(_) => {
            let call = called(statement)?;
            let root = root_name(&call.callee)?;
            match &call.callee {
                Expression::Identifier(_) if root == "beforeEach" => {
                    call.arguments.first()?.as_expression().map(Some)
                }
                Expression::Identifier(_) if OTHER_HOOKS.contains(&root) => Some(None),
                callee if registers(callee, true) || is_suite(callee) => Some(None),
                // `it.skip(..)`, `vi.mock(..)`
                _ => matches!(root, "it" | "test" | "specify" | "vi" | "jest").then_some(None),
            }
        }
        Statement::ImportDeclaration(_)
        | Statement::FunctionDeclaration(_)
        | Statement::VariableDeclaration(_)
        | Statement::ClassDeclaration(_)
        | Statement::TSTypeAliasDeclaration(_)
        | Statement::TSInterfaceDeclaration(_)
        | Statement::EmptyStatement(_) => {
            let mut hidden = HiddenHook::default();
            hidden.visit_statement(statement);
            (!hidden.found).then_some(None)
        }
        _ => None,
    }
}

/// A declaration that registers a hook, or hands a call a function that
/// assigns something: `const done = useAccount(() => (account = rich));`.
#[derive(Default)]
struct HiddenHook {
    found: bool,
    calls: usize,
}

impl<'a> Visit<'a> for HiddenHook {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.found |= name.name == "beforeEach";
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.calls += 1;
        walk::walk_call_expression(self, call);
        self.calls -= 1;
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.found |= self.calls > 0;
        walk::walk_assignment_expression(self, assignment);
    }
}

/// Whether code uses one of `names`.
struct Named<'n> {
    names: &'n BTreeSet<String>,
    found: bool,
}

impl<'a> Visit<'a> for Named<'_> {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.found |= self.names.contains(name.name.as_str());
    }
}

/// The types of a file, which name a class and do nothing with it.
#[derive(Default)]
struct Types(Vec<Range<usize>>);

impl<'a> Visit<'a> for Types {
    fn visit_ts_type_annotation(&mut self, annotation: &TSTypeAnnotation<'a>) {
        self.0.push(range(annotation.span));
    }
}

/// One statement of the test before the assertion. Of an earlier assertion
/// only what it evaluates counts: if it fails, so does the test.
fn run_before<'a>(
    statement: &'a Statement<'a>,
    frame: usize,
    version: &mut Version<'a>,
) -> Option<Given<'a>> {
    let run = &mut version.run;
    let expression = match statement {
        Statement::ExpressionStatement(only) => match &only.expression {
            Expression::AwaitExpression(awaited) => &awaited.argument,
            other => other,
        },
        statement => return run.run_in(statement, frame).map(|()| Given::default()),
    };
    let assertion = match expression {
        Expression::CallExpression(call) if root_name(&call.callee) == Some("expect") => call,
        _ => return run.run_in(statement, frame).map(|()| Given::default()),
    };
    let matcher = assertion.callee.as_member_expression()?;
    let mut given = Given {
        by_content: matcher
            .static_property_name()
            .is_some_and(|name| CONTENT_MATCHERS.contains(&name)),
        ..Given::default()
    };
    if let Expression::CallExpression(expect) = matcher.object() {
        for observed in run.arguments(&expect.arguments, frame)? {
            // `expect(() => c.take(5)).toThrow()` calls it.
            if matches!(observed, Value::Func(_)) {
                if !matches!(matcher.static_property_name()?, "toThrow" | "toThrowError") {
                    return None;
                }
                given.called = Some(match run.call(&observed, Vec::new()) {
                    Some(_) => None,
                    None => Some(run.thrown.take()?),
                });
            } else {
                given.values.push(observed);
            }
        }
    } else if !matches!(matcher.object(), Expression::Identifier(_)) {
        // `.not`, `.resolves`: the observed value stands further in.
        let expect = matcher.object().as_member_expression()?.object();
        let Expression::CallExpression(expect) = expect else {
            return None;
        };
        let observed = run.arguments(&expect.arguments, frame)?;
        if observed.iter().any(|value| matches!(value, Value::Func(_))) {
            return None;
        }
        given.values.extend(observed);
    }
    given
        .values
        .extend(run.arguments(&assertion.arguments, frame)?);
    Some(given)
}
