//! Execution and observation of imported Effect programs.
//!
//! This is a deliberately bounded interpreter of the *test*, not an Effect
//! runtime. A value constructed by an Effect factory carries no execution
//! credit until an admitted runner, delegated yield, or Effect-aware test
//! consumes it. Returning an Effect from `map` or from a generator leaves a
//! nested value; only `flatMap` or a delegated yield consumes that value.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[path = "effect_program_eval.rs"]
mod eval;
#[path = "effect_program_value.rs"]
mod value;

/// What one test establishes about the changed deferred program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectProgramDisposition {
    NotExecuted,
    ExecutedUnobserved,
    Observed,
    Unresolved,
}

/// The channel whose value the changed source contributes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectProgramChannel {
    Success,
    Error,
    Defect,
    Unknown,
}

/// Modeled completion of the entire selected test, not one assertion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectProgramTestCompletion {
    Completed,
    AssertionFailed,
    Unresolved,
}

pub(crate) fn exact_assertion_accepts(actual: &str, expected: &str, matcher: &str) -> Option<bool> {
    value::exact_assertion_accepts(actual, expected, matcher)
}

pub(crate) fn same_completed_payload(before: &str, after: &str) -> Option<bool> {
    value::same_completed_payload(before, after)
}

/// Evidence belongs to one test and one executed program. This is not itself
/// permission to promote a finding: the caller must also establish that the
/// old and new changed values discriminate under the selected assertion.
#[derive(Clone, Debug)]
pub(crate) struct EffectProgramEvidence {
    /// Forced eager analysis may prove an ordinary test independently of
    /// Effect. Such a witness does not require an Effect compatibility pin.
    pub(crate) requires_effect_profile: bool,
    pub(crate) test_completion: EffectProgramTestCompletion,
    pub(crate) disposition: EffectProgramDisposition,
    pub(crate) channel: EffectProgramChannel,
    pub(crate) assertion_line: Option<usize>,
    pub(crate) assertion_index: Option<usize>,
    pub(crate) observations: Vec<EffectProgramObservation>,
    pub(crate) executions: Vec<EffectProgramExecution>,
    pub(crate) changed_value: Option<String>,
    pub(crate) reason: &'static str,
}

/// Completed owner invocations, including results that no assertion observes.
#[derive(Clone, Debug)]
pub(crate) struct EffectProgramExecution {
    pub(crate) execution: usize,
    pub(crate) completed_value: Option<String>,
}

/// One executed assertion, retaining its identity within the extracted test.
#[derive(Clone, Debug)]
pub(crate) struct EffectProgramObservation {
    /// The owner invocation is stable across evaluation of the same test.
    /// Repeated calls at one assertion cannot borrow each other's inputs.
    pub(crate) execution: usize,
    pub(crate) assertion_line: usize,
    pub(crate) assertion_index: usize,
    /// Whole completed payload before the assertion selects an object field.
    pub(crate) completed_value: Option<String>,
    pub(crate) changed_value: Option<String>,
}

/// Resolve an Effect-owned deferred program and interpret one related test.
/// An unrelated imported package with the same member names is never Effect.
pub(crate) fn analyze(
    owner: &TypeScriptOwner,
    candidate: &TypeScriptRelatedCandidate<'_>,
    line: usize,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<EffectProgramEvidence> {
    analyze_inner(owner, candidate, line, alias_map, workspace_root, false)
}

/// Analyze an ordinary eager candidate only after another candidate established
/// that this owner has an Effect path. This lets a real ordinary test keep its
/// witness when a separate Effect test discards the owner's result.
pub(crate) fn analyze_eager(
    owner: &TypeScriptOwner,
    candidate: &TypeScriptRelatedCandidate<'_>,
    line: usize,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<EffectProgramEvidence> {
    analyze_inner(owner, candidate, line, alias_map, workspace_root, true)
}

fn analyze_inner(
    owner: &TypeScriptOwner,
    candidate: &TypeScriptRelatedCandidate<'_>,
    line: usize,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    force_eager: bool,
) -> Option<EffectProgramEvidence> {
    if candidate.test.effect_execution == TypeScriptEffectTestExecution::Unresolved {
        return Some(EffectProgramEvidence {
            requires_effect_profile: true,
            test_completion: EffectProgramTestCompletion::Unresolved,
            disposition: EffectProgramDisposition::Unresolved,
            channel: EffectProgramChannel::Unknown,
            assertion_line: None,
            assertion_index: None,
            observations: Vec::new(),
            executions: Vec::new(),
            changed_value: None,
            reason: "effect_test_registration_unresolved",
        });
    }
    let source = owner.source_text.as_deref()?;
    let imports = ApiImports::new(&owner.imports);
    let test = candidate.test;
    // Ordinary-only candidates need no Effect parsing or package I/O. File
    // imports are sufficient only for this cheap refusal; positive admission
    // below checks the actual candidate body rather than other tests' imports.
    if !force_eager
        && imports.bindings.is_empty()
        && test.effect_execution == TypeScriptEffectTestExecution::Ordinary
        && !test
            .imports_in_file
            .iter()
            .any(|import| import.source == "effect" || import.source.starts_with("effect/"))
    {
        return None;
    }
    let mut names: Vec<String> =
        classifier::ts_owner_call_names(candidate, owner, alias_map, workspace_root)
            .into_iter()
            .map(str::to_owned)
            .collect();
    for import in test.imports_in_file.iter().filter(|import| {
        related_tests::import_source_matches_owner(
            import,
            &test.file,
            owner,
            alias_map,
            workspace_root,
        )
    }) {
        if import.imported.as_deref() == Some(owner.name.as_str()) {
            names.push(import.local.clone());
        } else if import.namespace {
            names.push(format!("{}.{}", import.local, owner.name));
        }
    }
    names.sort();
    names.dedup();
    let owner = owner.clone();
    let test = test.clone();
    let source = source.to_owned();
    let workspace_root = workspace_root.map(Path::to_path_buf);
    // Use the adapter's bounded parse worker. The combined input makes the
    // nesting admission cover deferred callbacks in both source files.
    let combined = format!("{source}\n{}", test.body_text);
    let file = owner.file.clone();
    parse_on_worker(&file, &combined, move |_, _, _| {
        let test_uses_effect = test_uses_effect(&test);
        let allow_eager = force_eager || test_uses_effect;
        let summary = summarize_owner(&owner, &source, &imports, line, allow_eager)?;
        let requires_effect_profile = summary.deferred || test_uses_effect;
        let version = requires_effect_profile
            .then(|| {
                workspace_root
                    .as_deref()
                    .map(|root| super::effect_profile::resolve(&owner.file, root).version)
            })
            .flatten()
            .unwrap_or(super::effect_profile::EffectVersion::Unresolved);
        let mut interpreter = eval::Interpreter::new(&test, names, &summary, version, &owner.file);
        interpreter.run_test();
        Some(interpreter.evidence(&summary, requires_effect_profile))
    })
    .ok()
    .flatten()
}

#[derive(Clone, Debug)]
struct OwnerSummary {
    channel: EffectProgramChannel,
    /// Source expression; its concrete result belongs to one invocation.
    output_expression: Option<String>,
    parameters: Vec<String>,
    changed_span: Option<oxc_span::Span>,
    unresolved: Option<&'static str>,
    /// A callable owner creates a program; a constant owner is the program.
    callable: bool,
    deferred: bool,
}

#[derive(Clone, Debug)]
enum ApiBinding {
    Effect,
    UnsupportedModule(&'static str),
    Root,
    Function(String),
    Pipe,
}

#[derive(Clone, Debug, Default)]
struct ApiImports {
    bindings: BTreeMap<String, ApiBinding>,
}

impl ApiImports {
    fn new(imports: &[TypeScriptImport]) -> Self {
        let mut bindings = BTreeMap::new();
        for import in imports {
            let binding = match import.source.as_str() {
                "effect" if import.namespace => Some(ApiBinding::Root),
                "effect" if import.imported.as_deref() == Some("Effect") => {
                    Some(ApiBinding::Effect)
                }
                "effect"
                    if import
                        .imported
                        .as_deref()
                        .and_then(unsupported_module)
                        .is_some() =>
                {
                    import
                        .imported
                        .as_deref()
                        .and_then(unsupported_module)
                        .map(ApiBinding::UnsupportedModule)
                }
                "effect" | "effect/Function" if import.imported.as_deref() == Some("pipe") => {
                    Some(ApiBinding::Pipe)
                }
                "effect/Effect" if import.namespace => Some(ApiBinding::Effect),
                "effect/Effect" => import.imported.as_ref().and_then(|name| {
                    (name != "default").then(|| ApiBinding::Function(name.clone()))
                }),
                source
                    if source
                        .strip_prefix("effect/")
                        .and_then(unsupported_module)
                        .is_some() =>
                {
                    source
                        .strip_prefix("effect/")
                        .and_then(unsupported_module)
                        .and_then(|module| {
                            if import.namespace {
                                Some(ApiBinding::UnsupportedModule(module))
                            } else {
                                import
                                    .imported
                                    .as_ref()
                                    .filter(|name| name.as_str() != "default")
                                    .map(|name| ApiBinding::Function(format!("{module}.{name}")))
                            }
                        })
                }
                _ => None,
            };
            if let Some(binding) = binding {
                bindings.insert(import.local.clone(), binding);
            }
        }
        Self { bindings }
    }

    fn method(&self, expression: &Expression<'_>, shadowed: &BTreeSet<String>) -> Option<String> {
        let parts = member_parts(expression)?;
        let root = parts.first()?;
        if shadowed.contains(root.as_str()) {
            return None;
        }
        match (self.bindings.get(root)?, parts.as_slice()) {
            (ApiBinding::Effect, [_, method]) => Some(method.clone()),
            (ApiBinding::UnsupportedModule(module), [_, method]) => {
                Some(format!("{module}.{method}"))
            }
            (ApiBinding::Root, [_, module, method]) if module == "Effect" => Some(method.clone()),
            (ApiBinding::Root, [_, module, method]) if unsupported_module(module).is_some() => {
                Some(format!("{module}.{method}"))
            }
            (ApiBinding::Function(method), [_]) => Some(method.clone()),
            (ApiBinding::Pipe, [_]) => Some("__pipe".to_owned()),
            (ApiBinding::Root, [_, method]) if method == "pipe" => Some("__pipe".to_owned()),
            _ => None,
        }
    }
}

fn unsupported_module(module: &str) -> Option<&'static str> {
    match module {
        "Layer" => Some("Layer"),
        "Stream" => Some("Stream"),
        "Schema" => Some("Schema"),
        "Fiber" => Some("Fiber"),
        "Context" => Some("Context"),
        "Ref" => Some("Ref"),
        _ => None,
    }
}

fn unsupported_reason(method: &str) -> Option<&'static str> {
    match method.split('.').next()? {
        "Layer" | "Context" => Some("effect_service_selection_unresolved"),
        "Stream" => Some("effect_stream_execution_unresolved"),
        "Schema" => Some("effect_schema_boundary_unresolved"),
        "Fiber" => Some("effect_fiber_completion_unresolved"),
        "Ref" => Some("effect_mutable_state_unresolved"),
        _ => None,
    }
}

fn member_parts(expression: &Expression<'_>) -> Option<Vec<String>> {
    match expression.get_inner_expression() {
        Expression::Identifier(identifier) => Some(vec![identifier.name.to_string()]),
        Expression::StaticMemberExpression(member) if !member.optional => {
            let mut parts = member_parts(&member.object)?;
            parts.push(member.property.name.to_string());
            Some(parts)
        }
        _ => None,
    }
}

fn text_for<'s>(source: &'s str, span: oxc_span::Span) -> Option<&'s str> {
    source.get(span.start as usize..span.end as usize)
}

fn summarize_owner(
    owner: &TypeScriptOwner,
    source: &str,
    imports: &ApiImports,
    line: usize,
    allow_eager: bool,
) -> Option<OwnerSummary> {
    let wrapped = format!("({source})");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, source_type_for(&owner.file)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return allow_eager.then(|| unknown_owner("effect_owner_parse_unresolved"));
    }
    let Statement::ExpressionStatement(statement) = parsed.program.body.first()? else {
        return None;
    };
    let expression = statement.expression.get_inner_expression();
    let relevant = allow_eager || program_uses_effect(&parsed.program, imports);
    let unresolved = || relevant.then(|| unknown_owner("effect_owner_flow_unresolved"));
    let (returned, callable, parameters) = match expression {
        Expression::ArrowFunctionExpression(arrow) => {
            if arrow.r#async {
                return unresolved();
            }
            let Some(parameters) = parameter_names(&arrow.params) else {
                return unresolved();
            };
            let Some(returned) = arrow_return(arrow) else {
                return unresolved();
            };
            (returned, true, parameters)
        }
        Expression::FunctionExpression(function) => {
            if function.r#async || function.generator {
                return unresolved();
            }
            let Some(parameters) = parameter_names(&function.params) else {
                return unresolved();
            };
            let Some(body) = &function.body else {
                return unresolved();
            };
            let Some(returned) = single_return(&body.statements) else {
                return unresolved();
            };
            (returned, true, parameters)
        }
        other => (other, false, Vec::new()),
    };
    let mut shadowed: BTreeSet<String> = parameters.iter().cloned().collect();
    if let Expression::FunctionExpression(function) = expression
        && let Some(identifier) = &function.id
    {
        // A named function expression binds its own name inside its body,
        // independently of the variable that exports it. That binding can
        // shadow an Effect import but is not an invocation parameter.
        shadowed.insert(identifier.name.to_string());
    }
    let mut summary = match summarize_program(returned, imports, &shadowed, &wrapped, 0) {
        Some(summary) => summary,
        None if allow_eager && callable => {
            let output_expression = text_for(&wrapped, returned.span()).map(str::to_owned);
            OwnerSummary {
                channel: EffectProgramChannel::Success,
                unresolved: output_expression
                    .is_none()
                    .then_some("effect_owner_output_unresolved"),
                output_expression,
                parameters: Vec::new(),
                changed_span: Some(returned.span()),
                callable: true,
                deferred: false,
            }
        }
        None => return unresolved(),
    };
    if callable {
        // A JavaScript function returning Effect.fn returns another function.
        // Calling its outer owner does not execute or construct the inner
        // callable program with the outer call's arguments.
        if summary.callable && summary.deferred && summary.unresolved.is_none() {
            return Some(unknown_owner("effect_nested_factory_unresolved"));
        }
        summary.parameters = parameters;
    }
    summary.callable |= callable;
    if let Some(span) = summary.changed_span {
        // A same-line value in another expression is not this changed sink.
        // The summary retains a value only if its own span covers this line.
        let changed_offset = line.checked_sub(owner.source_start_line());
        let first = wrapped
            .get(..span.start as usize)
            .map(|prefix| prefix.matches('\n').count());
        let last = wrapped
            .get(..span.end as usize)
            .map(|prefix| prefix.matches('\n').count());
        if !matches!((changed_offset, first, last), (Some(changed), Some(first), Some(last)) if first <= changed && changed <= last)
        {
            summary.output_expression = None;
            summary.unresolved = Some("effect_changed_sink_unresolved");
        }
    }
    Some(summary)
}

fn parameter_names(parameters: &FormalParameters<'_>) -> Option<Vec<String>> {
    if parameters.rest.is_some()
        || parameters.items.len() > 16
        || parameters
            .items
            .iter()
            .any(|parameter| parameter.initializer.is_some() || !parameter.decorators.is_empty())
    {
        return None;
    }
    let names: Vec<String> = parameters
        .items
        .iter()
        .map(|parameter| match &parameter.pattern {
            BindingPattern::BindingIdentifier(identifier) => Some(identifier.name.to_string()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let unique: BTreeSet<String> = names.iter().cloned().collect();
    (unique.len() == names.len()).then_some(names)
}

fn arrow_return<'a, 'b>(arrow: &'a ArrowFunctionExpression<'b>) -> Option<&'a Expression<'b>> {
    if arrow.expression {
        match arrow.body.statements.first()? {
            Statement::ExpressionStatement(statement) => Some(&statement.expression),
            _ => None,
        }
    } else {
        single_return(&arrow.body.statements)
    }
}

fn single_return<'a, 'b>(statements: &'a [Statement<'b>]) -> Option<&'a Expression<'b>> {
    match statements {
        [Statement::ReturnStatement(statement)] => statement.argument.as_ref(),
        _ => None,
    }
}

fn summarize_program(
    expression: &Expression<'_>,
    imports: &ApiImports,
    shadowed: &BTreeSet<String>,
    source: &str,
    depth: usize,
) -> Option<OwnerSummary> {
    if depth > 16 {
        return Some(unknown_owner("effect_analysis_budget"));
    }
    let Expression::CallExpression(call) = expression.get_inner_expression() else {
        return imports
            .method(expression, shadowed)
            .and_then(|method| unsupported_reason(&method))
            .map(unknown_owner);
    };
    let method = match imports.method(&call.callee, shadowed) {
        Some(method) => method,
        None if imports.method(&call.callee, &BTreeSet::new()).is_some() => {
            return Some(unknown_owner("effect_api_identity_unresolved"));
        }
        None => return None,
    };
    if let Some(reason) = unsupported_reason(&method) {
        return Some(unknown_owner(reason));
    }
    if matches!(
        method.as_str(),
        "succeed" | "fail" | "die" | "sync" | "gen" | "fn" | "fnUntraced"
    ) && call.arguments.len() != 1
    {
        return Some(unknown_owner("effect_factory_arguments_unresolved"));
    }
    let first = call.arguments.first().and_then(Argument::as_expression);
    let mut parameters = Vec::new();
    let (channel, leaf) = match method.as_str() {
        "succeed" => (EffectProgramChannel::Success, first),
        "fail" => (EffectProgramChannel::Error, first),
        "die" => (EffectProgramChannel::Defect, first),
        "sync" => {
            let leaf = match first? {
                Expression::ArrowFunctionExpression(arrow) if !arrow.r#async => {
                    if !parameter_names(&arrow.params).is_some_and(|names| names.is_empty()) {
                        return Some(unknown_owner("effect_callback_parameters_unresolved"));
                    }
                    arrow_return(arrow)
                }
                Expression::FunctionExpression(function)
                    if !function.generator && !function.r#async =>
                {
                    if function.id.is_some()
                        || !parameter_names(&function.params).is_some_and(|names| names.is_empty())
                    {
                        return Some(unknown_owner("effect_callback_parameters_unresolved"));
                    }
                    function
                        .body
                        .as_ref()
                        .and_then(|body| single_return(&body.statements))
                }
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                    return Some(unknown_owner("effect_async_callback_unresolved"));
                }
                _ => None,
            };
            (EffectProgramChannel::Success, leaf)
        }
        "gen" | "fn" | "fnUntraced" => {
            let callback = call
                .arguments
                .iter()
                .rev()
                .find_map(Argument::as_expression)?;
            let Expression::FunctionExpression(function) = callback.get_inner_expression() else {
                return Some(unknown_owner("effect_generator_body_unresolved"));
            };
            if !function.generator || function.r#async || function.id.is_some() {
                return Some(unknown_owner("effect_generator_body_unresolved"));
            }
            let Some(callback_parameters) = parameter_names(&function.params) else {
                return Some(unknown_owner("effect_callback_parameters_unresolved"));
            };
            if method == "gen" && !callback_parameters.is_empty() {
                return Some(unknown_owner("effect_callback_parameters_unresolved"));
            }
            parameters = callback_parameters;
            let statements = &function.body.as_ref()?.statements;
            match statements.as_slice() {
                [Statement::ReturnStatement(returned)] => {
                    if let Some(Expression::YieldExpression(yielded)) = returned
                        .argument
                        .as_ref()
                        .map(Expression::get_inner_expression)
                    {
                        if !yielded.delegate {
                            return Some(unknown_owner("effect_generator_flow_unresolved"));
                        }
                        let shadows = shadowed
                            .iter()
                            .cloned()
                            .chain(parameters.iter().cloned())
                            .collect();
                        let mut summary = summarize_program(
                            yielded.argument.as_ref()?,
                            imports,
                            &shadows,
                            source,
                            depth + 1,
                        )?;
                        if summary.callable && summary.unresolved.is_none() {
                            return Some(unknown_owner("effect_yield_input_unresolved"));
                        }
                        summary.callable = matches!(method.as_str(), "fn" | "fnUntraced");
                        summary.parameters = parameters;
                        return Some(summary);
                    }
                    (EffectProgramChannel::Success, returned.argument.as_ref())
                }
                // A bare delegated yield discards a success payload. The
                // generator's result is undefined, not the yielded value.
                [Statement::ExpressionStatement(_)] => {
                    return Some(unknown_owner("effect_generator_return_unresolved"));
                }
                _ => return Some(unknown_owner("effect_generator_flow_unresolved")),
            }
        }
        "runSync" | "runSyncExit" | "runPromise" | "runPromiseExit" => return None,
        "fnUntracedEager" | "mapEager" | "flatMapEager" => {
            return Some(unknown_owner("effect_eager_execution_unresolved"));
        }
        _ => return Some(unknown_owner("effect_combinator_unresolved")),
    };
    let output_expression = leaf
        .and_then(|leaf| text_for(source, leaf.span()))
        .map(str::to_owned);
    Some(OwnerSummary {
        channel,
        unresolved: output_expression
            .is_none()
            .then_some("effect_changed_value_unresolved"),
        output_expression,
        parameters,
        changed_span: leaf.map(GetSpan::span),
        callable: matches!(method.as_str(), "fn" | "fnUntraced"),
        deferred: true,
    })
}

fn literal_value(expression: &Expression<'_>) -> bool {
    value::is_literal(expression)
}

/// The concrete payload selected by the actual assertion. A sibling field
/// cannot observe the changed field merely because both share an object.
fn project_literal(source: &str, path: &[String]) -> Option<String> {
    if path.is_empty() {
        return Some(source.to_owned());
    }
    let source = format!("({source})");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &source, SourceType::ts()).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let Statement::ExpressionStatement(statement) = parsed.program.body.first()? else {
        return None;
    };
    let mut expression = statement.expression.get_inner_expression();
    for part in path {
        let Expression::ObjectExpression(object) = expression else {
            return None;
        };
        expression = object
            .properties
            .iter()
            .find_map(|property| match property {
                ObjectPropertyKind::ObjectProperty(property)
                    if property.key.static_name().as_deref() == Some(part.as_str()) =>
                {
                    Some(property.value.get_inner_expression())
                }
                _ => None,
            })?;
    }
    literal_value(expression)
        .then(|| text_for(&source, expression.span()).map(str::to_owned))
        .flatten()
}

fn unknown_owner(reason: &'static str) -> OwnerSummary {
    OwnerSummary {
        channel: EffectProgramChannel::Unknown,
        output_expression: None,
        parameters: Vec::new(),
        changed_span: None,
        unresolved: Some(reason),
        callable: true,
        deferred: true,
    }
}

fn test_uses_effect(test: &TypeScriptTest) -> bool {
    if test.effect_execution != TypeScriptEffectTestExecution::Ordinary {
        return true;
    }
    let imports = ApiImports::new(&test.imports_in_file);
    if imports.bindings.is_empty() {
        return false;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &test.body_text, source_type_for(&test.file)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return false;
    }
    program_uses_effect(&parsed.program, &imports)
}

fn program_uses_effect(program: &oxc_ast::ast::Program<'_>, imports: &ApiImports) -> bool {
    struct Finder<'a> {
        imports: &'a ApiImports,
        found: bool,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Finder<'_> {
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if self
                .imports
                .method(&call.callee, &BTreeSet::new())
                .is_some()
            {
                self.found = true;
            }
            oxc_ast_visit::walk::walk_call_expression(self, call);
        }
    }
    let mut finder = Finder {
        imports,
        found: false,
    };
    oxc_ast_visit::Visit::visit_program(&mut finder, program);
    finder.found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_assertion_records_distinct_invocation_payloads() -> Result<(), String> {
        // This tests the interpreter contract with an explicit recorded
        // assertion. The extractor does not currently admit arbitrary local
        // assertion closures, so a CLI negative would not exercise pairing.
        let mut test = super::super::tests::exact_value_test(
            "price",
            "Effect.runSync(price(input))",
            "'blocked'",
        );
        test.line = 1;
        test.body_text = "it('price', () => { const check = (input: number) => expect(Effect.runSync(price(input))).toBe('blocked'); Effect.runSync(price(10)); check(9); check(11); });".to_owned();
        test.assertions
            .first_mut()
            .ok_or("missing fixture assertion")?
            .line = 1;
        test.imports_in_file = vec![TypeScriptImport {
            source: "effect".to_owned(),
            imported: Some("Effect".to_owned()),
            local: "Effect".to_owned(),
            namespace: false,
        }]
        .into();
        let mut versions = Vec::new();
        for operator in [">=", ">"] {
            let summary = OwnerSummary {
                channel: EffectProgramChannel::Success,
                output_expression: Some(format!("value {operator} 10 ? 'eligible' : 'blocked'")),
                parameters: vec!["value".to_owned()],
                changed_span: None,
                unresolved: None,
                callable: true,
                deferred: true,
            };
            let mut interpreter = eval::Interpreter::new(
                &test,
                vec!["price".to_owned()],
                &summary,
                super::super::effect_profile::EffectVersion::V4,
                Path::new("src/price.ts"),
            );
            interpreter.run_test();
            let evidence = interpreter.evidence(&summary, true);
            assert_eq!(evidence.disposition, EffectProgramDisposition::Observed);
            assert_eq!(
                evidence.test_completion,
                EffectProgramTestCompletion::AssertionFailed
            );
            assert_eq!(evidence.observations.len(), 2);
            assert_eq!(evidence.executions.len(), 3);
            let first = evidence.observations.first().ok_or("first execution")?;
            let second = evidence.observations.get(1).ok_or("second execution")?;
            assert_eq!(first.assertion_index, second.assertion_index);
            assert_ne!(first.execution, second.execution);
            assert_eq!(first.changed_value.as_deref(), Some("\"blocked\""));
            assert_eq!(second.changed_value.as_deref(), Some("\"eligible\""));
            assert_eq!(first.changed_value, first.completed_value);
            assert_eq!(second.changed_value, second.completed_value);
            let discarded = evidence.executions.first().ok_or("discarded execution")?;
            assert!(
                evidence
                    .observations
                    .iter()
                    .all(|observation| observation.execution != discarded.execution)
            );
            assert_eq!(
                discarded.completed_value.as_deref(),
                Some(if operator == ">=" {
                    "\"eligible\""
                } else {
                    "\"blocked\""
                })
            );
            versions.push(
                evidence
                    .observations
                    .iter()
                    .map(|observation| (observation.execution, observation.changed_value.clone()))
                    .collect::<Vec<_>>(),
            );
        }
        assert_eq!(versions.first(), versions.get(1));
        Ok(())
    }
}
