//! Runs a test up to its assertion, for an owner that is a class.
//!
//! What `account.balance` is depends on every statement before it, so the
//! reader takes the hooks of the enclosing suites in order, then the
//! statements of the test, and only then the assertion. One of them it cannot
//! read ends the reading. State that outlives a test is not followed: a name
//! of the file or a suite counts only once a `beforeEach` of this test has
//! assigned it.

use super::*;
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

impl<'a> TestFile<'a> {
    /// The frame in which the assertion at `at` runs, after everything before
    /// it did.
    pub(super) fn replayed(&self, at: u32, version: &mut Version<'a>) -> Option<usize> {
        // Tests that run side by side share what the hooks assign.
        if self.source().contains("concurrent") {
            return None;
        }
        let mut statements = self.statements();
        let mut outer = None;
        let mut hooks = Vec::new();
        loop {
            let position = statements
                .iter()
                .position(|statement| holds(statement.span(), at))?;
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
            for (hook, frame) in hooks {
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
            for statement in &body.statements {
                if holds(statement.span(), at) {
                    return Some(inside);
                }
                run_before(statement, inside, version)?;
            }
            return None;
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

/// One statement of the test before the assertion. Of an earlier assertion
/// only what it evaluates counts: if it fails, so does the test.
fn run_before<'a>(
    statement: &'a Statement<'a>,
    frame: usize,
    version: &mut Version<'a>,
) -> Option<()> {
    let run = &mut version.run;
    let expression = match statement {
        Statement::ExpressionStatement(only) => match &only.expression {
            Expression::AwaitExpression(awaited) => &awaited.argument,
            other => other,
        },
        statement => return run.run_in(statement, frame),
    };
    let Expression::CallExpression(assertion) = expression else {
        return run.run_in(statement, frame);
    };
    if root_name(&assertion.callee) != Some("expect") {
        return run.run_in(statement, frame);
    }
    let matcher = assertion.callee.as_member_expression()?;
    if let Expression::CallExpression(expect) = matcher.object() {
        for observed in run.arguments(&expect.arguments, frame)? {
            // `expect(() => c.take(5)).toThrow()` calls it.
            if matches!(observed, Value::Func(_)) {
                if !matches!(matcher.static_property_name()?, "toThrow" | "toThrowError") {
                    return None;
                }
                if run.call(&observed, Vec::new()).is_none() && run.thrown.take().is_none() {
                    return None;
                }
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
    }
    run.arguments(&assertion.arguments, frame).map(|_| ())
}
