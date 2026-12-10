//! Bounded local program flow used by `effect_program`.

use super::*;

const MAX_STEPS: usize = 512;
const MAX_DEPTH: usize = 24;
const MAX_SOURCE_BYTES: usize = 64 * 1024;

type Environment = BTreeMap<String, Value>;

#[derive(Clone, Debug)]
struct Closure {
    source: String,
    environment: Environment,
    line: usize,
}

#[derive(Clone, Debug)]
struct Origin {
    execution: usize,
    channel: EffectProgramChannel,
    /// Reading an Exit or Result's tag observes only the wrapper tag, not
    /// the changed success/error payload.
    wrapper: Option<&'static str>,
    payload: bool,
    path: Vec<String>,
}

#[derive(Clone, Debug)]
enum Value {
    Plain,
    Undefined,
    Literal(String),
    Origin(Origin),
    Program(Box<Program>),
    Promise(Box<Program>, bool, usize),
    Closure(Closure),
    Unknown,
}

#[derive(Clone, Debug)]
enum Program {
    Owner(usize, EffectProgramChannel),
    Succeed(Value),
    Fail(Value),
    Die(Value),
    Sync(Closure),
    Gen(Closure),
    Map(Value, Closure, bool),
    Tap(Value, Value),
    As(Value, Value),
    Ignore(Value),
    Exit(Value),
    Result(Value, &'static str),
    Catch(Value, Closure),
    Unknown,
}

#[derive(Clone, Debug)]
enum Completion {
    Value(Value),
    Failure(Value),
    Defect,
    AssertionFailure,
    Unknown,
}

pub(super) struct Interpreter<'t> {
    test: &'t TypeScriptTest,
    owner_names: Vec<String>,
    imports: ApiImports,
    summary: &'t OwnerSummary,
    owner_file: &'t Path,
    executions: BTreeSet<usize>,
    payloads: BTreeMap<usize, String>,
    observed: Vec<(usize, usize, usize, Vec<String>)>,
    unresolved: Option<&'static str>,
    next_execution: usize,
    pending_runners: BTreeSet<usize>,
    next_runner: usize,
    steps: usize,
    depth: usize,
    in_generator: bool,
    failure: Option<Completion>,
    completion: EffectProgramTestCompletion,
    version: super::super::effect_profile::EffectVersion,
}

impl<'t> Interpreter<'t> {
    pub(super) fn new(
        test: &'t TypeScriptTest,
        owner_names: Vec<String>,
        summary: &'t OwnerSummary,
        version: super::super::effect_profile::EffectVersion,
        owner_file: &'t Path,
    ) -> Self {
        Self {
            test,
            owner_names,
            imports: ApiImports::new(&test.imports_in_file),
            summary,
            owner_file,
            executions: BTreeSet::new(),
            payloads: BTreeMap::new(),
            observed: Vec::new(),
            unresolved: None,
            next_execution: 0,
            pending_runners: BTreeSet::new(),
            next_runner: 0,
            steps: 0,
            depth: 0,
            in_generator: false,
            failure: None,
            completion: EffectProgramTestCompletion::Unresolved,
            version,
        }
    }

    pub(super) fn run_test(&mut self) {
        if self.test.effect_execution == TypeScriptEffectTestExecution::Unresolved {
            self.unresolved = Some("effect_test_registration_unresolved");
            return;
        }
        let source = self.test.body_text.clone();
        if source.len() > MAX_SOURCE_BYTES {
            self.unresolved = Some("effect_analysis_budget");
            return;
        }
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &source, source_type_for(&self.test.file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            self.unresolved = Some("effect_test_parse_unresolved");
            return;
        }
        let mut environment = Environment::new();
        for binding in self
            .test
            .scope_bindings
            .iter()
            .filter(|binding| !binding.file_level)
        {
            environment.insert(binding.name.clone(), Value::Unknown);
        }
        let callback = parsed.program.body.iter().find_map(|statement| {
            let Statement::ExpressionStatement(statement) = statement else {
                return None;
            };
            let Expression::CallExpression(call) = statement.expression.get_inner_expression()
            else {
                return None;
            };
            call.arguments.iter().rev().find_map(|argument| {
                let expression = argument.as_expression()?;
                matches!(
                    expression.get_inner_expression(),
                    Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                )
                .then_some(expression)
            })
        });
        let Some(callback) = callback else {
            self.unresolved = Some("effect_test_callback_unresolved");
            return;
        };
        let closure = self.closure(callback, &environment, &source, self.test.line);
        let Value::Closure(closure) = closure else {
            self.unresolved = Some("effect_test_callback_unresolved");
            return;
        };
        let allow_async = self.test.effect_execution == TypeScriptEffectTestExecution::Ordinary;
        let initial = self.invoke(&closure, Vec::new(), false, allow_async);
        let Completion::Value(value) = initial else {
            self.test_completion(initial);
            return;
        };
        let completion = match self.test.effect_execution {
            TypeScriptEffectTestExecution::Effect => self.execute(value),
            TypeScriptEffectTestExecution::Ordinary => {
                // Vitest awaits a returned Promise, but an Effect is not a
                // Promise and is not executed by an ordinary test callback.
                match value {
                    Value::Promise(program, exit, runner) => {
                        self.run_promise(*program, exit, runner)
                    }
                    Value::Unknown => Completion::Unknown,
                    _ => Completion::Value(Value::Plain),
                }
            }
            TypeScriptEffectTestExecution::LegacyScoped => {
                if self.version == super::super::effect_profile::EffectVersion::V3 {
                    self.execute(value)
                } else {
                    self.unresolved = Some("effect_legacy_scoped_profile_unresolved");
                    Completion::Unknown
                }
            }
            TypeScriptEffectTestExecution::Unresolved => {
                self.unresolved = Some("effect_test_registration_unresolved");
                Completion::Unknown
            }
        };
        self.test_completion(completion);
    }

    fn test_completion(&mut self, completion: Completion) {
        match completion {
            Completion::Failure(_) | Completion::Defect => {
                self.unresolved = Some("effect_test_failure_unresolved");
                self.completion = EffectProgramTestCompletion::Unresolved;
            }
            Completion::Unknown => {
                self.unresolved
                    .get_or_insert("effect_test_completion_unresolved");
                self.completion = EffectProgramTestCompletion::Unresolved;
            }
            Completion::AssertionFailure => {
                // The failing assertion is itself executed evidence. The
                // caller compares whole-test completion across versions so
                // two tests that both fail cannot donate a discriminator.
                self.completion = EffectProgramTestCompletion::AssertionFailed;
            }
            Completion::Value(_) => {
                self.completion = EffectProgramTestCompletion::Completed;
            }
        }
    }

    pub(super) fn evidence(
        &self,
        summary: &OwnerSummary,
        requires_effect_profile: bool,
    ) -> EffectProgramEvidence {
        let observations: Vec<EffectProgramObservation> = self
            .observed
            .iter()
            .filter(|(execution, _, _, _)| self.executions.contains(execution))
            .map(|(execution, line, index, path)| EffectProgramObservation {
                execution: *execution,
                assertion_line: *line,
                assertion_index: *index,
                completed_value: self.payloads.get(execution).cloned(),
                changed_value: self
                    .payloads
                    .get(execution)
                    .and_then(|value| project_literal(value, path)),
            })
            .collect();
        let selected = observations.last();
        let pending = (!self.pending_runners.is_empty()).then_some("effect_completion_not_awaited");
        let (disposition, assertion_line, reason) =
            if let Some(reason) = summary.unresolved.or(self.unresolved).or(pending) {
                (EffectProgramDisposition::Unresolved, None, reason)
            } else if let Some(selected) = selected {
                (
                    EffectProgramDisposition::Observed,
                    Some(selected.assertion_line),
                    "effect_executed_value_observed",
                )
            } else if self.executions.is_empty() {
                (
                    EffectProgramDisposition::NotExecuted,
                    None,
                    "effect_program_not_executed",
                )
            } else {
                (
                    EffectProgramDisposition::ExecutedUnobserved,
                    None,
                    "effect_executed_value_unobserved",
                )
            };
        EffectProgramEvidence {
            requires_effect_profile,
            test_completion: if disposition == EffectProgramDisposition::Unresolved {
                EffectProgramTestCompletion::Unresolved
            } else {
                self.completion
            },
            disposition,
            channel: summary.channel,
            assertion_line,
            assertion_index: selected.map(|selected| selected.assertion_index),
            changed_value: selected.and_then(|selected| selected.changed_value.clone()),
            observations,
            executions: self
                .executions
                .iter()
                .map(|execution| EffectProgramExecution {
                    execution: *execution,
                    completed_value: self.payloads.get(execution).cloned(),
                })
                .collect(),
            reason,
        }
    }

    fn budget(&mut self) -> bool {
        self.steps += 1;
        if self.steps > MAX_STEPS || self.depth > MAX_DEPTH {
            self.unresolved = Some("effect_analysis_budget");
            false
        } else {
            true
        }
    }

    fn closure(
        &self,
        expression: &Expression<'_>,
        environment: &Environment,
        source: &str,
        line: usize,
    ) -> Value {
        let Some(text) = text_for(source, expression.span()) else {
            return Value::Unknown;
        };
        let offset = source
            .get(..expression.span().start as usize)
            .map_or(0, |text| text.matches('\n').count());
        Value::Closure(Closure {
            source: text.to_owned(),
            environment: environment.clone(),
            line: line + offset,
        })
    }

    fn invoke(
        &mut self,
        closure: &Closure,
        arguments: Vec<Value>,
        generator: bool,
        allow_async: bool,
    ) -> Completion {
        if !self.budget() {
            return Completion::Unknown;
        }
        self.depth += 1;
        let prior_generator = self.in_generator;
        let prior_failure = self.failure.take();
        self.in_generator = generator;
        let source = format!("({})", closure.source);
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &source, source_type_for(&self.test.file)).parse();
        let result = if parsed.panicked || !parsed.errors.is_empty() {
            self.unresolved = Some("effect_callback_parse_unresolved");
            Completion::Unknown
        } else {
            let expression = parsed
                .program
                .body
                .first()
                .and_then(|statement| match statement {
                    Statement::ExpressionStatement(statement) => {
                        Some(statement.expression.get_inner_expression())
                    }
                    _ => None,
                });
            match expression {
                Some(Expression::ArrowFunctionExpression(arrow))
                    if !generator && (allow_async || !arrow.r#async) =>
                {
                    let mut environment = closure.environment.clone();
                    self.bind_parameters(&arrow.params, arguments, &mut environment);
                    if arrow.expression {
                        match arrow.body.statements.first() {
                            Some(Statement::ExpressionStatement(statement)) => {
                                Completion::Value(self.expression(
                                    &statement.expression,
                                    &mut environment,
                                    &source,
                                    closure.line,
                                ))
                            }
                            _ => Completion::Unknown,
                        }
                    } else {
                        self.statements(
                            &arrow.body.statements,
                            &mut environment,
                            &source,
                            closure.line,
                        )
                    }
                }
                Some(Expression::FunctionExpression(function))
                    if function.generator == generator && (allow_async || !function.r#async) =>
                {
                    let mut environment = closure.environment.clone();
                    if let Some(identifier) = &function.id {
                        environment.insert(identifier.name.to_string(), Value::Unknown);
                    }
                    self.bind_parameters(&function.params, arguments, &mut environment);
                    match function.body.as_ref() {
                        Some(body) => self.statements(
                            &body.statements,
                            &mut environment,
                            &source,
                            closure.line,
                        ),
                        None => Completion::Unknown,
                    }
                }
                _ => {
                    self.unresolved = Some("effect_callback_kind_unresolved");
                    Completion::Unknown
                }
            }
        };
        let result = self.failure.take().unwrap_or(result);
        self.failure = prior_failure;
        self.in_generator = prior_generator;
        self.depth = self.depth.saturating_sub(1);
        result
    }

    fn bind_parameters(
        &mut self,
        parameters: &FormalParameters<'_>,
        arguments: Vec<Value>,
        environment: &mut Environment,
    ) {
        if parameters.rest.is_some() {
            self.unresolved = Some("effect_parameter_binding_unresolved");
        }
        for (index, parameter) in parameters.items.iter().enumerate() {
            if parameter.initializer.is_some() || !parameter.decorators.is_empty() {
                self.unresolved = Some("effect_parameter_binding_unresolved");
            }
            if let BindingPattern::BindingIdentifier(identifier) = &parameter.pattern {
                environment.insert(
                    identifier.name.to_string(),
                    arguments.get(index).cloned().unwrap_or(Value::Unknown),
                );
            } else {
                self.unresolved = Some("effect_parameter_binding_unresolved");
            }
        }
    }

    fn statements(
        &mut self,
        statements: &[Statement<'_>],
        environment: &mut Environment,
        source: &str,
        line: usize,
    ) -> Completion {
        // A lexical binding shadows an import throughout its block, even
        // before the declaration (where JavaScript's TDZ throws).
        let local_names: Vec<String> = statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::VariableDeclaration(declaration) => Some(
                    declaration
                        .declarations
                        .iter()
                        .filter_map(|declarator| match &declarator.id {
                            BindingPattern::BindingIdentifier(identifier) => {
                                Some(identifier.name.to_string())
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        for name in &local_names {
            environment.insert(name.clone(), Value::Unknown);
        }
        for statement in statements {
            if !self.budget() || self.failure.is_some() {
                break;
            }
            match statement {
                Statement::VariableDeclaration(declaration) => {
                    for declarator in &declaration.declarations {
                        let value = declarator.init.as_ref().map_or(Value::Plain, |expression| {
                            self.expression(expression, environment, source, line)
                        });
                        match &declarator.id {
                            BindingPattern::BindingIdentifier(identifier) => {
                                environment.insert(identifier.name.to_string(), value);
                            }
                            _ => {
                                self.unresolved = Some("effect_local_binding_unresolved");
                            }
                        }
                    }
                }
                Statement::ExpressionStatement(statement) => {
                    self.expression(&statement.expression, environment, source, line);
                }
                Statement::ReturnStatement(statement) => {
                    return Completion::Value(
                        statement
                            .argument
                            .as_ref()
                            .map_or(Value::Plain, |expression| {
                                self.expression(expression, environment, source, line)
                            }),
                    );
                }
                Statement::EmptyStatement(_) => {}
                Statement::BlockStatement(block) => {
                    let result =
                        self.statements(&block.body, &mut environment.clone(), source, line);
                    if !matches!(result, Completion::Value(Value::Plain)) {
                        return result;
                    }
                }
                _ => {
                    self.unresolved = Some("effect_control_flow_unresolved");
                    return Completion::Unknown;
                }
            }
        }
        Completion::Value(Value::Plain)
    }

    fn expression(
        &mut self,
        expression: &Expression<'_>,
        environment: &mut Environment,
        source: &str,
        line: usize,
    ) -> Value {
        if self.failure.is_some() || !self.budget() {
            return Value::Unknown;
        }
        let expression = expression.get_inner_expression();
        if !self.summary.callable && self.is_owner_reference(expression, environment) {
            return self.owner_program(Vec::new());
        }
        match expression {
            Expression::Identifier(identifier) => {
                if let Some(value) = environment.get(identifier.name.as_str()) {
                    // A callback handed to an opaque function may write a
                    // captured binding even though that callback was not
                    // interpreted. Never use its initializer as a later
                    // concrete owner input or observation.
                    if self
                        .test
                        .written_locals_in_file
                        .iter()
                        .any(|name| name == identifier.name.as_str())
                    {
                        return Value::Unknown;
                    }
                    return value.clone();
                }
                Value::Plain
            }
            Expression::CallExpression(call) => self.call(call, environment, source, line),
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                self.closure(expression, environment, source, line)
            }
            Expression::AwaitExpression(awaited) => {
                let value = self.expression(&awaited.argument, environment, source, line);
                match value {
                    Value::Promise(program, exit, runner) => {
                        match self.run_promise(*program, exit, runner) {
                            Completion::Value(value) => value,
                            failure => {
                                self.failure = Some(failure);
                                Value::Unknown
                            }
                        }
                    }
                    other => other,
                }
            }
            Expression::YieldExpression(yielded) => {
                if !self.in_generator || !yielded.delegate {
                    self.unresolved = Some("effect_yield_unresolved");
                    return Value::Unknown;
                }
                let value = yielded
                    .argument
                    .as_ref()
                    .map_or(Value::Unknown, |argument| {
                        self.expression(argument, environment, source, line)
                    });
                if self.failure.is_some() {
                    return Value::Unknown;
                }
                match self.execute(value) {
                    Completion::Value(value) => value,
                    failure => {
                        self.failure = Some(failure);
                        Value::Unknown
                    }
                }
            }
            Expression::StaticMemberExpression(member) if !member.optional => {
                let value = self.expression(&member.object, environment, source, line);
                match value {
                    Value::Origin(mut origin) => {
                        let member = member.property.name.as_str();
                        if let Some(wrapper) = origin.wrapper {
                            if member == "_tag" {
                                let success = origin.channel == EffectProgramChannel::Success;
                                let tag = match (wrapper, success) {
                                    ("Exit" | "Result", true) => "\"Success\"",
                                    ("Exit" | "Result", false) => "\"Failure\"",
                                    ("Either", true) => "\"Right\"",
                                    ("Either", false) => "\"Left\"",
                                    _ => return Value::Unknown,
                                };
                                // A tag can establish assertion liveness but
                                // carries no changed payload Origin credit.
                                return Value::Literal(tag.to_owned());
                            }
                            if wrapper == "Exit"
                                && origin.channel == EffectProgramChannel::Error
                                && member == "cause"
                            {
                                // An Exit failure contains a Cause; it is not
                                // the raw typed error exposed by Result/Either.
                                self.unresolved = Some("effect_cause_payload_unresolved");
                                return Value::Unknown;
                            }
                            let is_payload = match wrapper {
                                "Exit" => match origin.channel {
                                    EffectProgramChannel::Success => member == "value",
                                    _ => member == "cause",
                                },
                                "Result" => match origin.channel {
                                    EffectProgramChannel::Success => member == "success",
                                    _ => member == "failure",
                                },
                                "Either" => match origin.channel {
                                    EffectProgramChannel::Success => member == "right",
                                    _ => member == "left",
                                },
                                _ => false,
                            };
                            if !is_payload {
                                return Value::Plain;
                            }
                            origin.wrapper = None;
                        } else {
                            origin.path.push(member.to_owned());
                        }
                        origin.payload = true;
                        Value::Origin(origin)
                    }
                    Value::Program(_) => Value::Plain,
                    Value::Plain | Value::Literal(_) => Value::Plain,
                    Value::Undefined => {
                        self.unresolved = Some("effect_undefined_member_unresolved");
                        self.failure = Some(Completion::Unknown);
                        Value::Unknown
                    }
                    _ => Value::Unknown,
                }
            }
            Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) => text_for(source, expression.span())
                .map_or(Value::Unknown, |text| Value::Literal(text.to_owned())),
            Expression::ObjectExpression(object) => {
                if literal_value(expression) {
                    return text_for(source, expression.span())
                        .map_or(Value::Unknown, |text| Value::Literal(text.to_owned()));
                }
                for property in &object.properties {
                    if let ObjectPropertyKind::ObjectProperty(property) = property {
                        let value = self.expression(&property.value, environment, source, line);
                        if matches!(value, Value::Origin(_)) {
                            self.unresolved = Some("effect_object_projection_unresolved");
                        }
                    }
                }
                Value::Plain
            }
            Expression::UnaryExpression(unary)
                if unary.operator == oxc_syntax::operator::UnaryOperator::Void =>
            {
                self.expression(&unary.argument, environment, source, line);
                Value::Undefined
            }
            Expression::UnaryExpression(_) => {
                let value = text_for(source, expression.span())
                    .and_then(|text| value::evaluate(&self.test.file, text, &[], &[]));
                match value {
                    Some(value) => Value::Literal(value),
                    None => {
                        self.unresolved = Some("effect_expression_unresolved");
                        Value::Unknown
                    }
                }
            }
            _ => {
                self.unresolved = Some("effect_expression_unresolved");
                Value::Unknown
            }
        }
    }

    fn owner_program(&mut self, arguments: Vec<Value>) -> Value {
        self.next_execution += 1;
        if self.summary.unresolved.is_none() {
            let arguments: Option<Vec<String>> = arguments
                .into_iter()
                .map(|argument| match argument {
                    Value::Literal(value) => Some(value),
                    _ => None,
                })
                .collect();
            match arguments {
                Some(arguments) if arguments.len() == self.summary.parameters.len() => {
                    let payload = self
                        .summary
                        .output_expression
                        .as_deref()
                        .and_then(|source| {
                            value::evaluate(
                                self.owner_file,
                                source,
                                &self.summary.parameters,
                                &arguments,
                            )
                        });
                    if let Some(payload) = payload {
                        self.payloads.insert(self.next_execution, payload);
                    } else {
                        self.unresolved
                            .get_or_insert("effect_owner_value_unresolved");
                    }
                }
                _ => {
                    self.unresolved
                        .get_or_insert("effect_owner_arguments_unresolved");
                }
            }
        }
        if !self.summary.deferred {
            self.executions.insert(self.next_execution);
            return Value::Origin(Origin {
                execution: self.next_execution,
                channel: self.summary.channel,
                wrapper: None,
                payload: true,
                path: Vec::new(),
            });
        }
        Value::Program(Box::new(Program::Owner(
            self.next_execution,
            self.summary.channel,
        )))
    }

    fn is_owner_reference(&self, expression: &Expression<'_>, environment: &Environment) -> bool {
        let Some(parts) = member_parts(expression) else {
            return false;
        };
        let Some(root) = parts.first() else {
            return false;
        };
        !environment.contains_key(root)
            && !self
                .test
                .written_locals_in_file
                .iter()
                .any(|name| name == root)
            && !self.replaced_member(&parts)
            && self.owner_names.contains(&parts.join("."))
    }

    fn replaced_member(&self, parts: &[String]) -> bool {
        self.test
            .member_replacements_in_file
            .iter()
            .any(|name| name == "*" || parts.iter().any(|part| part == name))
    }

    fn call(
        &mut self,
        call: &oxc_ast::ast::CallExpression<'_>,
        environment: &mut Environment,
        source: &str,
        line: usize,
    ) -> Value {
        if call.optional {
            self.unresolved = Some("effect_optional_call_unresolved");
            return Value::Unknown;
        }
        if self.assertion(call, environment, source, line) {
            return Value::Plain;
        }
        let shadows: BTreeSet<String> = environment
            .keys()
            .cloned()
            .chain(self.test.written_locals_in_file.iter().cloned())
            .collect();
        if let Some(method) = self.imports.method(&call.callee, &shadows) {
            // The enum-use stability fact deliberately rejects *all* calls.
            // Callable Effect imports instead use the file-wide write and
            // replacement facts plus the interpreter's lexical bindings.
            if member_parts(&call.callee).is_some_and(|parts| self.replaced_member(&parts)) {
                self.unresolved = Some("effect_api_identity_unresolved");
                return Value::Unknown;
            }
            if method == "__pipe" {
                let Some(first) = call.arguments.first().and_then(Argument::as_expression) else {
                    self.unresolved = Some("effect_pipe_input_unresolved");
                    return Value::Unknown;
                };
                let value = self.expression(first, environment, source, line);
                return self.pipe(
                    value,
                    &call.arguments[1..],
                    &shadows,
                    environment,
                    source,
                    line,
                );
            }
            let arguments = call
                .arguments
                .iter()
                .map(|argument| match argument.as_expression() {
                    Some(expression) => self.expression(expression, environment, source, line),
                    None => Value::Unknown,
                })
                .collect();
            if self.failure.is_some() {
                return Value::Unknown;
            }
            return self.effect_call(&method, arguments);
        }
        if self.summary.callable && self.is_owner_reference(&call.callee, environment) {
            let arguments = call
                .arguments
                .iter()
                .map(|argument| {
                    argument
                        .as_expression()
                        .map_or(Value::Unknown, |expression| {
                            self.expression(expression, environment, source, line)
                        })
                })
                .collect();
            if self.failure.is_some() {
                return Value::Unknown;
            }
            return self.owner_program(arguments);
        }
        if let Expression::Identifier(identifier) = call.callee.get_inner_expression() {
            if let Some(Value::Closure(closure)) =
                environment.get(identifier.name.as_str()).cloned()
            {
                let arguments = call
                    .arguments
                    .iter()
                    .map(|argument| {
                        argument
                            .as_expression()
                            .map_or(Value::Unknown, |expression| {
                                self.expression(expression, environment, source, line)
                            })
                    })
                    .collect();
                if self.failure.is_some() {
                    return Value::Unknown;
                }
                return match self.invoke(&closure, arguments, false, false) {
                    Completion::Value(value) => value,
                    failure => {
                        self.failure = Some(failure);
                        Value::Unknown
                    }
                };
            }
        }
        if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() {
            if self.summary.callable && self.is_owner_reference(&member.object, environment) {
                self.unresolved = Some("effect_owner_invocation_unresolved");
                return Value::Unknown;
            }
            if member.property.name == "pipe" {
                let value = self.expression(&member.object, environment, source, line);
                return self.pipe(value, &call.arguments, &shadows, environment, source, line);
            }
            // JavaScript evaluates the receiver even when its method is
            // outside this interpreter. In particular, a Promise continuation
            // does not erase the runner that already constructed its Promise.
            let receiver = self.expression(&member.object, environment, source, line);
            self.opaque_receiver(receiver);
        } else if let Expression::ComputedMemberExpression(member) =
            call.callee.get_inner_expression()
        {
            let receiver = self.expression(&member.object, environment, source, line);
            self.expression(&member.expression, environment, source, line);
            self.opaque_receiver(receiver);
        }
        if let Expression::CallExpression(callee) = call.callee.get_inner_expression() {
            // A bound invocation such as owner.bind(null)() must retain the
            // inner call's unresolved owner identity.
            self.call(callee, environment, source, line);
        }
        // An opaque function may execute or replace a program passed to it.
        // Preserve that uncertainty instead of asserting that it is inert.
        for argument in &call.arguments {
            if let Some(expression) = argument.as_expression() {
                let value = self.expression(expression, environment, source, line);
                if matches!(
                    value,
                    Value::Program(_) | Value::Origin(_) | Value::Promise(_, _, _)
                ) {
                    self.unresolved = Some("effect_opaque_call_unresolved");
                }
            }
        }
        Value::Unknown
    }

    fn opaque_receiver(&mut self, receiver: Value) {
        if matches!(
            receiver,
            Value::Program(_) | Value::Origin(_) | Value::Promise(_, _, _) | Value::Closure(_)
        ) {
            self.unresolved
                .get_or_insert("effect_opaque_member_call_unresolved");
        }
    }

    fn pipe(
        &mut self,
        mut value: Value,
        operations: &[Argument<'_>],
        shadows: &BTreeSet<String>,
        environment: &mut Environment,
        source: &str,
        line: usize,
    ) -> Value {
        for argument in operations {
            if self.failure.is_some() {
                return Value::Unknown;
            }
            let Some(operation) = argument
                .as_expression()
                .map(Expression::get_inner_expression)
            else {
                self.unresolved = Some("effect_pipe_operator_unresolved");
                return Value::Unknown;
            };
            let Expression::CallExpression(operation) = operation else {
                // These typed-error wrappers are unary operators. Resolve
                // their import identity and use the same version gates as a
                // direct call; arbitrary bare functions remain unmodeled.
                let Some(method) = self
                    .imports
                    .method(operation, shadows)
                    .filter(|method| matches!(method.as_str(), "result" | "either"))
                else {
                    self.unresolved = Some("effect_pipe_operator_unresolved");
                    return Value::Unknown;
                };
                if member_parts(operation).is_some_and(|parts| self.replaced_member(&parts)) {
                    self.unresolved = Some("effect_api_identity_unresolved");
                    return Value::Unknown;
                }
                value = self.effect_call(&method, vec![value]);
                continue;
            };
            let Some(method) = self.imports.method(&operation.callee, shadows) else {
                self.unresolved = Some("effect_pipe_operator_unresolved");
                return Value::Unknown;
            };
            if member_parts(&operation.callee).is_some_and(|parts| self.replaced_member(&parts)) {
                self.unresolved = Some("effect_api_identity_unresolved");
                return Value::Unknown;
            }
            let mut arguments = vec![value];
            arguments.extend(operation.arguments.iter().map(|argument| {
                argument
                    .as_expression()
                    .map_or(Value::Unknown, |expression| {
                        self.expression(expression, environment, source, line)
                    })
            }));
            if self.failure.is_some() {
                return Value::Unknown;
            }
            value = self.effect_call(&method, arguments);
        }
        value
    }

    fn effect_call(&mut self, method: &str, mut arguments: Vec<Value>) -> Value {
        if let Some(reason) = unsupported_reason(method) {
            self.unresolved = Some(reason);
            return Value::Unknown;
        }
        use super::super::effect_profile::EffectVersion;
        if matches!(
            (self.version, method),
            (EffectVersion::V3, "result" | "catch") | (EffectVersion::V4, "either" | "catchAll")
        ) {
            self.unresolved = Some("effect_api_profile_mismatch");
            return Value::Unknown;
        }
        let first = if arguments.is_empty() {
            Value::Unknown
        } else {
            arguments.remove(0)
        };
        let second = if arguments.is_empty() {
            Value::Unknown
        } else {
            arguments.remove(0)
        };
        let program = match method {
            "succeed" => Program::Succeed(first),
            "fail" => Program::Fail(first),
            "die" => Program::Die(first),
            "sync" => match first {
                Value::Closure(closure) => Program::Sync(closure),
                _ => Program::Unknown,
            },
            "gen" => match first {
                Value::Closure(closure) => Program::Gen(closure),
                _ => Program::Unknown,
            },
            "map" | "flatMap" => match second {
                Value::Closure(closure) => Program::Map(first, closure, method == "flatMap"),
                _ => Program::Unknown,
            },
            "tap" => Program::Tap(first, second),
            "as" => Program::As(first, second),
            "asVoid" => Program::As(first, Value::Undefined),
            "ignore" => Program::Ignore(first),
            "exit" => Program::Exit(first),
            "result" => Program::Result(first, "Result"),
            "either" => Program::Result(first, "Either"),
            "catchAll" | "catch" => match second {
                Value::Closure(closure) => Program::Catch(first, closure),
                _ => Program::Unknown,
            },
            "runSync" | "runSyncExit" => {
                let previous_observation = self.observed.clone();
                let outcome = self.execute(first);
                return if method == "runSyncExit" {
                    self.observed = previous_observation;
                    self.materialize(outcome, "Exit")
                } else {
                    match outcome {
                        Completion::Value(value) => value,
                        failure => {
                            self.failure = Some(failure);
                            Value::Unknown
                        }
                    }
                };
            }
            "runPromise" | "runPromiseExit" => {
                return match first {
                    Value::Program(program) => {
                        self.next_runner += 1;
                        self.pending_runners.insert(self.next_runner);
                        Value::Promise(program, method == "runPromiseExit", self.next_runner)
                    }
                    _ => {
                        self.unresolved = Some("effect_runner_input_unresolved");
                        Value::Unknown
                    }
                };
            }
            "runFork" | "fork" | "forkChild" | "forkScoped" | "forkDaemon" => {
                self.unresolved = Some("effect_fiber_completion_unresolved");
                return Value::Unknown;
            }
            "provide" | "provideService" | "provideServiceEffect" => {
                self.unresolved = Some("effect_service_selection_unresolved");
                Program::Unknown
            }
            "catchAllCause" | "catchCause" | "sandbox" | "unsandbox" => {
                self.unresolved = Some("effect_cause_recovery_unresolved");
                Program::Unknown
            }
            "fnUntracedEager" | "mapEager" | "flatMapEager" => {
                self.unresolved = Some("effect_eager_execution_unresolved");
                Program::Unknown
            }
            _ => {
                self.unresolved = Some("effect_combinator_unresolved");
                Program::Unknown
            }
        };
        Value::Program(Box::new(program))
    }

    fn run_promise(&mut self, program: Program, exit: bool, runner: usize) -> Completion {
        self.pending_runners.remove(&runner);
        let previous_observation = self.observed.clone();
        let outcome = self.execute(Value::Program(Box::new(program)));
        if exit {
            self.observed = previous_observation;
            Completion::Value(self.materialize(outcome, "Exit"))
        } else {
            outcome
        }
    }

    fn execute(&mut self, value: Value) -> Completion {
        if let Some(failure) = &self.failure {
            return failure.clone();
        }
        if !self.budget() {
            return Completion::Unknown;
        }
        let Value::Program(program) = value else {
            self.unresolved = Some("effect_runner_input_unresolved");
            return Completion::Unknown;
        };
        self.depth += 1;
        let outcome = match *program {
            Program::Owner(execution, channel) => {
                self.executions.insert(execution);
                let value = Value::Origin(Origin {
                    execution,
                    channel,
                    wrapper: None,
                    payload: true,
                    path: Vec::new(),
                });
                match channel {
                    EffectProgramChannel::Success => Completion::Value(value),
                    EffectProgramChannel::Error => Completion::Failure(value),
                    EffectProgramChannel::Defect => Completion::Defect,
                    EffectProgramChannel::Unknown => Completion::Unknown,
                }
            }
            Program::Succeed(value) => Completion::Value(value),
            Program::Fail(value) => Completion::Failure(value),
            Program::Die(value) => {
                let _ = value;
                Completion::Defect
            }
            Program::Sync(closure) => self.invoke(&closure, Vec::new(), false, false),
            Program::Gen(closure) => self.invoke(&closure, Vec::new(), true, false),
            Program::Map(program, closure, flatten) => match self.execute(program) {
                Completion::Value(value) => {
                    match self.invoke(&closure, vec![value], false, false) {
                        Completion::Value(value) if flatten => self.execute(value),
                        other => other,
                    }
                }
                other => other,
            },
            Program::Tap(program, observer) => match self.execute(program) {
                Completion::Value(value) => {
                    let outcome = match observer {
                        Value::Closure(closure) => {
                            self.invoke(&closure, vec![value.clone()], false, false)
                        }
                        observer => Completion::Value(observer),
                    };
                    match outcome {
                        Completion::Value(observer) => match self.execute(observer) {
                            Completion::Value(_) => Completion::Value(value),
                            other => other,
                        },
                        other => other,
                    }
                }
                other => other,
            },
            Program::As(program, replacement) => match self.execute(program) {
                Completion::Value(_) => Completion::Value(replacement),
                other => other,
            },
            Program::Ignore(program) => match self.execute(program) {
                Completion::Value(_) | Completion::Failure(_) => {
                    Completion::Value(Value::Undefined)
                }
                other => other,
            },
            Program::Exit(program) => {
                // An assertion is a defect. `exit` captures it, so an
                // assertion inside the captured region is not by itself a
                // discriminator visible to the test runner.
                let previous_observation = self.observed.clone();
                let outcome = self.execute(program);
                self.observed = previous_observation;
                Completion::Value(self.materialize(outcome, "Exit"))
            }
            Program::Result(program, wrapper) => {
                let outcome = self.execute(program);
                Completion::Value(self.materialize(outcome, wrapper))
            }
            Program::Catch(program, closure) => match self.execute(program) {
                Completion::Failure(error) => {
                    match self.invoke(&closure, vec![error], false, false) {
                        Completion::Value(value) => self.execute(value),
                        other => other,
                    }
                }
                other => other,
            },
            Program::Unknown => {
                self.unresolved = Some("effect_program_flow_unresolved");
                Completion::Unknown
            }
        };
        let outcome = self.failure.take().unwrap_or(outcome);
        self.depth = self.depth.saturating_sub(1);
        outcome
    }

    fn materialize(&mut self, outcome: Completion, wrapper: &'static str) -> Value {
        match outcome {
            Completion::Value(Value::Origin(mut origin))
            | Completion::Failure(Value::Origin(mut origin)) => {
                origin.wrapper = Some(wrapper);
                origin.payload = false;
                Value::Origin(origin)
            }
            Completion::Value(_) | Completion::Failure(_) => Value::Plain,
            Completion::Defect if wrapper != "Exit" => {
                self.failure = Some(Completion::Defect);
                Value::Unknown
            }
            Completion::AssertionFailure if wrapper != "Exit" => {
                self.failure = Some(Completion::AssertionFailure);
                Value::Unknown
            }
            Completion::AssertionFailure => {
                self.unresolved
                    .get_or_insert("effect_assertion_defect_captured");
                Value::Unknown
            }
            Completion::Defect => {
                self.unresolved = Some("effect_defect_payload_unresolved");
                Value::Unknown
            }
            Completion::Unknown => Value::Unknown,
        }
    }

    fn assertion(
        &mut self,
        call: &oxc_ast::ast::CallExpression<'_>,
        environment: &mut Environment,
        source: &str,
        line: usize,
    ) -> bool {
        let Expression::StaticMemberExpression(matcher) = call.callee.get_inner_expression() else {
            return false;
        };
        let Expression::CallExpression(expect) = matcher.object.get_inner_expression() else {
            return false;
        };
        let Some(actual) = expect.arguments.first().and_then(Argument::as_expression) else {
            return false;
        };
        let Some(actual_text) = text_for(source, actual.span()) else {
            return false;
        };
        let assertion_line = line
            + source
                .get(..call.span.start as usize)
                .map_or(0, |text| text.matches('\n').count());
        let expected_text = call
            .arguments
            .first()
            .and_then(Argument::as_expression)
            .and_then(|expected| text_for(source, expected.span()));
        let assertion = self
            .test
            .assertions
            .iter()
            .enumerate()
            .find(|(_, assertion)| {
                assertion.line == assertion_line
                    && assertion.matcher == matcher.property.name.as_str()
                    && assertion.argument_count == call.arguments.len()
                    && assertion
                        .observed_expression
                        .as_deref()
                        .is_some_and(|observed| observed.trim() == actual_text.trim())
                    && match (
                        assertion.expected_value_or_variant.as_deref(),
                        expected_text,
                    ) {
                        (Some(recorded), Some(actual)) => recorded.trim() == actual.trim(),
                        (None, _) => true,
                        _ => false,
                    }
            });
        let Some((index, assertion)) = assertion else {
            return false;
        };
        let strength = assertion.oracle_strength.rank();
        let expected = assertion.expected_value_or_variant.clone();
        let matcher_name = assertion.matcher.clone();
        let exact = matches!(matcher_name.as_str(), "toBe" | "toEqual" | "toStrictEqual");
        let value = self.expression(actual, environment, source, line);
        if self.failure.is_some() {
            // The actual argument failed before expect could run.
            return true;
        }
        if expect.arguments.len() != 1 {
            self.unresolved = Some("effect_assertion_arguments_unresolved");
            self.failure = Some(Completion::Unknown);
            return true;
        }
        if matches!(&value, Value::Unknown) && exact && expected.is_some() {
            // Closures capture JavaScript bindings by reference. A closure
            // constructed before a later const initializer can therefore
            // read a value the captured snapshot could not yet resolve.
            // Unknown is not evidence that the executed assertion is weak.
            self.unresolved
                .get_or_insert("effect_observed_value_unresolved");
        }
        let literal = match &value {
            Value::Literal(text) => Some(text.clone()),
            Value::Origin(origin) if origin.payload && origin.wrapper.is_none() => self
                .payloads
                .get(&origin.execution)
                .and_then(|payload| project_literal(payload, &origin.path)),
            _ => None,
        };
        let tracked = match &value {
            Value::Origin(origin)
                if strength >= OracleStrength::Strong.rank()
                    && expected.is_some()
                    && exact
                    && call.arguments.len() == 1
                    && origin.payload
                    && origin.wrapper.is_none() =>
            {
                self.observed
                    .push((origin.execution, assertion_line, index, origin.path.clone()));
                true
            }
            _ => false,
        };
        let accepted = if exact && call.arguments.len() == 1 {
            literal.as_deref().and_then(|actual| {
                expected
                    .as_deref()
                    .and_then(|expected| exact_assertion_accepts(actual, expected, &matcher_name))
            })
        } else if call.arguments.is_empty() {
            let defined = match &value {
                Value::Undefined => Some(false),
                Value::Literal(_)
                | Value::Program(_)
                | Value::Promise(_, _, _)
                | Value::Closure(_) => Some(true),
                Value::Origin(origin) if origin.wrapper.is_some() || literal.is_some() => {
                    Some(true)
                }
                _ => None,
            };
            match matcher_name.as_str() {
                "toBeDefined" => defined,
                "toBeUndefined" => defined.map(|defined| !defined),
                "toBeTruthy" | "toBeFalsy" => {
                    let truthy = match &value {
                        Value::Undefined => Some(false),
                        Value::Program(_) | Value::Promise(_, _, _) | Value::Closure(_) => {
                            Some(true)
                        }
                        Value::Origin(origin) if origin.wrapper.is_some() => Some(true),
                        _ => literal.as_deref().and_then(value::truthy),
                    };
                    truthy.map(|truthy| (matcher_name == "toBeTruthy") == truthy)
                }
                _ => None,
            }
        } else {
            None
        };
        match accepted {
            Some(true) => {}
            Some(false) => {
                if !tracked {
                    self.unresolved
                        .get_or_insert("effect_assertion_failure_unresolved");
                }
                self.failure = Some(Completion::AssertionFailure);
            }
            None => {
                self.unresolved
                    .get_or_insert("effect_assertion_outcome_unresolved");
                self.failure = Some(Completion::Unknown);
            }
        }
        true
    }
}
