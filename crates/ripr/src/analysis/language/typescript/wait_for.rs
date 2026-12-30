//! RIPR-SPEC-0243 rule 31 (#21732): assertions a polling `waitFor` waits on.
//!
//! `await waitFor(() => { expect(send).toHaveBeenCalledWith(1); })` retries
//! its callback until it stops throwing and rejects when it never does, so a
//! passing test proves that every unconditional assertion of the callback
//! held in one attempt. Testing Library's `waitFor` and Vitest's
//! `vi.waitFor` both do this, and both await a promise the callback returns.
//!
//! One attempt is less than an assertion that runs once at the end: a check
//! that something has NOT happened, or how often it has happened so far, can
//! hold on the first attempt and stop holding later, and a value the test
//! already holds (`result.current.status`, a queried element) can pass
//! through the expected one on its way to another. Only a recorded mock
//! call, which stays recorded, and a fresh call of a function the file
//! imports are collected (fail closed); nothing a condition, an early exit or
//! a `waitFor` the test does not await stands in front of is.

use super::*;
use oxc_span::GetSpan;

/// Modules whose `waitFor` export rejects when its callback never passes.
/// `@testing-library/react-hooks` is absent: its `waitFor` reads the
/// callback's return value.
const WAIT_FOR_MODULES: &[&str] = &[
    "@solidjs/testing-library",
    "@testing-library/angular",
    "@testing-library/dom",
    "@testing-library/preact",
    "@testing-library/react",
    "@testing-library/react-native",
    "@testing-library/react/pure",
    "@testing-library/svelte",
    "@testing-library/vue",
];

/// Matchers whose result can pass on an early attempt and fail on a later
/// one, because they read how many calls there are so far or which is last.
const ATTEMPT_DEPENDENT_MATCHERS: &[&str] = &[
    "toHaveBeenCalledTimes",
    "toBeCalledTimes",
    "toHaveReturnedTimes",
    "toReturnTimes",
    "toHaveBeenLastCalledWith",
    "lastCalledWith",
    "toHaveLastReturnedWith",
    "lastReturnedWith",
    "toHaveBeenCalledOnce",
    "toHaveBeenCalledExactlyOnceWith",
];

/// The file's module-level names through which a test reaches a `waitFor`
/// that polls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WaitForBindings {
    /// Locals bound to a Testing Library `waitFor`.
    functions: Vec<String>,
    /// Locals bound to Vitest's `vi`, whose member is `waitFor`.
    vitest_objects: Vec<String>,
    /// Locals of functions the file may import from its own modules, which a
    /// callback calls anew on every attempt.
    functions_under_test: Vec<String>,
}

impl WaitForBindings {
    /// The bindings `test` sees: its file's imports, without the names the test
    /// or its suites bind again.
    pub(super) fn of_test(test: &TypeScriptTest) -> Self {
        let mut bindings = Self::default();
        for import in test
            .imports_in_file
            .iter()
            .filter(|import| !import.namespace)
        {
            bindings.bind(&import.source, import.imported.as_deref(), &import.local);
        }
        bindings.without_shadowed(|local| {
            test.scope_bindings
                .iter()
                .any(|binding| binding.name == local)
        })
    }

    /// Record one named import of `module`.
    pub(super) fn bind(&mut self, module: &str, imported: Option<&str>, local: &str) {
        match imported {
            Some("waitFor") if WAIT_FOR_MODULES.contains(&module) => {
                self.functions.push(local.to_string());
            }
            Some("vi" | "vitest") if module == "vitest" => {
                self.vitest_objects.push(local.to_string());
            }
            Some(_) if !WAIT_FOR_MODULES.contains(&module) => {
                self.functions_under_test.push(local.to_string());
            }
            _ => {}
        }
    }

    /// These bindings minus every name `is_shadowed` reports.
    pub(super) fn without_shadowed(&self, is_shadowed: impl Fn(&str) -> bool) -> Self {
        let kept = |names: &[String]| {
            names
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect()
        };
        Self {
            functions: kept(&self.functions),
            vitest_objects: kept(&self.vitest_objects),
            functions_under_test: kept(&self.functions_under_test),
        }
    }

    /// Whether a passing attempt of the callback settles what `assertion`
    /// says: a recorded mock call, or the value of `owner(args)` (with an
    /// optional `await` and member path) computed in that attempt.
    pub(super) fn settles(&self, assertion: &TypeScriptAssertion) -> bool {
        matches!(assertion.oracle_kind, OracleKind::MockExpectation)
            || assertion
                .observed_expression
                .as_deref()
                .is_some_and(|observed| self.is_fresh_call(observed))
    }

    fn is_fresh_call(&self, observed: &str) -> bool {
        let allocator = Allocator::default();
        // Read as a module, whose top level admits the callback's `await`.
        let parsed = Parser::new(&allocator, observed, SourceType::tsx()).parse();
        let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
            return false;
        };
        if parsed.panicked || !parsed.errors.is_empty() {
            return false;
        }
        let mut current = statement.expression.get_inner_expression();
        loop {
            current = match current {
                Expression::AwaitExpression(awaited) => awaited.argument.get_inner_expression(),
                Expression::StaticMemberExpression(member) => member.object.get_inner_expression(),
                Expression::CallExpression(call) => {
                    return matches!(&call.callee, Expression::Identifier(name)
                        if self
                            .functions_under_test
                            .iter()
                            .any(|local| *local == name.name.as_str()));
                }
                _ => return false,
            };
        }
    }

    fn is_polling_callee(&self, callee: &Expression<'_>) -> bool {
        match callee.get_inner_expression() {
            Expression::Identifier(name) => self
                .functions
                .iter()
                .any(|local| *local == name.name.as_str()),
            Expression::StaticMemberExpression(member) if !member.optional => {
                member.property.name == "waitFor"
                    && matches!(member.object.get_inner_expression(), Expression::Identifier(object)
                        if self.vitest_objects.iter().any(|local| *local == object.name.as_str()))
            }
            _ => false,
        }
    }
}

/// The names a file re-exports from another module. They are recorded among
/// its imports but bind nothing in it, so the same name in a test is some
/// other binding.
pub(super) fn reexported_names(statements: &[Statement<'_>]) -> Vec<String> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::ExportNamedDeclaration(export) if export.source.is_some() => Some(export),
            _ => None,
        })
        .flat_map(|export| &export.specifiers)
        .flat_map(|specifier| [&specifier.local, &specifier.exported])
        .filter_map(super::owners::module_export_name_text)
        .collect()
}

/// The callback of an awaited or returned polling call (`awaited` is the
/// caller's fact), when its body is one whose every reached statement runs on
/// each attempt.
pub(super) fn polled_callback<'c, 'a>(
    call: &'c oxc_ast::ast::CallExpression<'a>,
    bindings: &WaitForBindings,
) -> Option<PolledCallback<'c, 'a>> {
    if !bindings.is_polling_callee(&call.callee) {
        return None;
    }
    // `waitFor(callback, options)`: no option turns a timeout into a pass.
    let (callback, options) = call.arguments.split_first()?;
    if options.len() > 1 || options.iter().any(Argument::is_spread) {
        return None;
    }
    let (statements, expression) = match callback {
        Argument::ArrowFunctionExpression(arrow) if no_parameters(&arrow.params) => {
            (&arrow.body.statements, arrow.expression)
        }
        Argument::FunctionExpression(function)
            if !function.generator && no_parameters(&function.params) =>
        {
            (&function.body.as_ref()?.statements, false)
        }
        _ => return None,
    };
    Some(PolledCallback {
        statements,
        expression,
    })
}

/// The body of a polled callback.
pub(super) struct PolledCallback<'c, 'a> {
    statements: &'c oxc_allocator::Vec<'a, Statement<'a>>,
    /// Whether the body is a concise arrow's one implicitly returned value.
    pub(super) expression: bool,
}

impl<'c, 'a> PolledCallback<'c, 'a> {
    /// The leading statements a passing attempt has certainly run, without
    /// the assertions an earlier attempt could satisfy on its own. A branch,
    /// loop, `try` or block ends them: it may skip an assertion or return.
    pub(super) fn settled_statements(
        &self,
    ) -> impl Iterator<Item = &'c Statement<'a>> + use<'c, 'a> {
        let mut returned = false;
        self.statements
            .iter()
            .take_while(move |statement| {
                let runs = !returned
                    && matches!(
                        statement,
                        Statement::ExpressionStatement(_)
                            | Statement::VariableDeclaration(_)
                            | Statement::ReturnStatement(_)
                    );
                returned |= matches!(statement, Statement::ReturnStatement(_));
                runs
            })
            .filter(|statement| match statement {
                Statement::ExpressionStatement(statement) => {
                    holds_after_a_passing_attempt(&statement.expression)
                }
                Statement::ReturnStatement(statement) => statement
                    .argument
                    .as_ref()
                    .is_some_and(holds_after_a_passing_attempt),
                _ => false,
            })
    }
}

/// `source` (one test registration) with each awaited or returned polling call
/// of the test body replaced by the statements of its callback, for a reader
/// that must account for every name of the test. The text keeps its length.
/// `None` when there is no such call, or one this cannot spell as statements.
pub(super) fn with_callbacks_inlined(
    registration: &Expression<'_>,
    source: &str,
    bindings: &WaitForBindings,
) -> Option<String> {
    let Expression::CallExpression(registration) = registration.get_inner_expression() else {
        return None;
    };
    let mut edited = source.as_bytes().to_vec();
    let mut found = false;
    for argument in &registration.arguments {
        let body = match argument {
            Argument::ArrowFunctionExpression(arrow) if !arrow.expression => &arrow.body,
            Argument::FunctionExpression(function) => match function.body.as_ref() {
                Some(body) => body,
                None => continue,
            },
            _ => continue,
        };
        for statement in &body.statements {
            let (span, value) = match statement {
                Statement::ExpressionStatement(statement) => {
                    match statement.expression.get_inner_expression() {
                        value @ Expression::AwaitExpression(_) => (statement.span, value),
                        _ => continue,
                    }
                }
                Statement::ReturnStatement(statement) => match statement.argument.as_ref() {
                    Some(value) => (statement.span, value.get_inner_expression()),
                    None => continue,
                },
                _ => continue,
            };
            let value = match value {
                Expression::AwaitExpression(awaited) => awaited.argument.get_inner_expression(),
                value => value,
            };
            let Expression::CallExpression(call) = value else {
                continue;
            };
            let Some(polled) = polled_callback(call, bindings) else {
                continue;
            };
            // Options can hold code (`onTimeout`).
            let plain_options = call.arguments.iter().skip(1).all(|options| {
                matches!(options, Argument::ObjectExpression(object)
                if object.properties.iter().all(|property| {
                    matches!(property, oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property)
                        if matches!(property.value, Expression::NumericLiteral(_)))
                }))
            });
            if !plain_options {
                return None;
            }
            let mut kept = Vec::new();
            for statement in polled.statements {
                let span = match statement {
                    Statement::ExpressionStatement(statement) => statement.expression.span(),
                    Statement::ReturnStatement(statement) => match statement.argument.as_ref() {
                        Some(value) => value.span(),
                        None => return None,
                    },
                    // A local of the callback can hide one of the test.
                    _ => return None,
                };
                kept.push((span.start as usize, span.end as usize));
            }
            blank_except(&mut edited, (span.start as usize, span.end as usize), &kept)?;
            found = true;
        }
    }
    found.then(|| String::from_utf8(edited).ok()).flatten()
}

/// Blanks the statement at `whole`, keeping line ends and the text of each
/// `kept` range, which a `;` ends.
fn blank_except(text: &mut [u8], whole: (usize, usize), kept: &[(usize, usize)]) -> Option<()> {
    let mut at = whole.0;
    for (start, end) in kept.iter().copied().chain([(whole.1, whole.1)]) {
        for byte in text.get_mut(at..start)? {
            if *byte != b'\n' && *byte != b'\r' {
                *byte = b' ';
            }
        }
        // The callback's own `}` or the call's `)` leaves room for it.
        if at > whole.0
            && let Some(byte) = text.get_mut(at)
            && *byte == b' '
        {
            *byte = b';';
        }
        at = end;
    }
    Some(())
}

fn no_parameters(parameters: &FormalParameters<'_>) -> bool {
    parameters.items.is_empty() && parameters.rest.is_none()
}

/// `false` when any step of the assertion's chain negates it (`.not`,
/// `notStrictEqual`, `t.not`) or reads the calls recorded so far.
fn holds_after_a_passing_attempt(expression: &Expression<'_>) -> bool {
    let mut current = expression.get_inner_expression();
    loop {
        current = match current {
            Expression::AwaitExpression(awaited) => awaited.argument.get_inner_expression(),
            Expression::CallExpression(call) => {
                if matches!(call.callee.get_inner_expression(), Expression::Identifier(name)
                    if negates(name.name.as_str()))
                {
                    return false;
                }
                call.callee.get_inner_expression()
            }
            Expression::StaticMemberExpression(member) => {
                let step = member.property.name.as_str();
                if negates(step) || ATTEMPT_DEPENDENT_MATCHERS.contains(&step) {
                    return false;
                }
                member.object.get_inner_expression()
            }
            _ => return true,
        };
    }
}

fn negates(step: &str) -> bool {
    step == "not"
        || step
            .strip_prefix("not")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
}
