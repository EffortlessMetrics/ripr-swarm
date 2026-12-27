//! Project directly imported Node and Vitest declarations into the shared
//! activation contract (#6453). Nothing here adds a test to the classifier.

use super::super::declaration_bindings::DeclarationBindings;
use super::*;
use crate::domain::test_activation::{
    Activation, ActivationGeneration, ExpectedOutcome, FactCertainty, FactCurrentness,
    Registration, Selection, TestActivationFactV1, TestIdentity,
};
use oxc_ast::ast::CallExpression;
use std::collections::BTreeSet;

/// Supplied by the framework/configuration owner. A registration alone
/// cannot establish whether only-mode or a file filter is in effect.
pub(crate) struct ActivationProfile {
    pub owner: String,
    pub config_key: String,
    pub currentness: FactCurrentness,
    pub file_selection: Selection,
    pub only_mode: bool,
}

pub(crate) fn project_activation(
    file: &Path,
    source: &str,
    profile: ActivationProfile,
) -> Result<Vec<TestActivationFactV1>, String> {
    use std::path::Component;
    if file.to_str().is_none()
        || (!cfg!(windows) && file.to_string_lossy().contains('\\'))
        || file
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Ok(Vec::new());
    }
    let file: std::path::PathBuf = file
        .components()
        .filter(|c| *c != Component::CurDir)
        .collect();
    if !is_test_file(&file) || is_typescript_declaration_file(&file) {
        return Ok(Vec::new());
    }
    parse_on_worker(&file, source, move |file, source, allocator| {
        let result = Parser::new(allocator, source, source_type_for(file)).parse();
        if !result.errors.is_empty() {
            return Vec::new();
        }
        let imports = extract_imports_for_test_file(&result.program.body);
        let admission = TypeScriptAdmissionContext::of_program(&result.program, &imports, file);
        let mut scan = Scan {
            profile,
            file,
            source: SourceText::new(source),
            runners: admission.runner_declaration_imports().cloned().collect(),
            bindings: DeclarationBindings::of_program(&result.program, &admission),
            hooks: HookCalls::of_program(&result.program, &imports, &admission),
            rows: Vec::new(),
        };
        let root = Scope {
            activation: Activation::Active,
            outcome: ExpectedOutcome::OrdinaryPass,
            focused: false,
            unresolved_focus: false,
            runner: None,
            suites: Vec::new(),
            hooks: Vec::new(),
            limitations: BTreeSet::new(),
            basis: BTreeSet::from([
                scan.profile.config_key.clone(),
                format!(
                    "{}:{}",
                    normalized_path(file),
                    crate::config::bytes_fingerprint(source.as_bytes())
                ),
                format!("only_mode:{}", scan.profile.only_mode),
            ]),
        };
        scan.statements(&result.program.body, root);
        scan.rows
    })
}

struct Scan<'a> {
    profile: ActivationProfile,
    file: &'a Path,
    source: SourceText<'a>,
    runners: Vec<TypeScriptImport>,
    bindings: DeclarationBindings,
    hooks: HookCalls,
    rows: Vec<TestActivationFactV1>,
}

#[derive(Clone)]
struct Scope {
    activation: Activation,
    outcome: ExpectedOutcome,
    focused: bool,
    unresolved_focus: bool,
    runner: Option<&'static str>,
    suites: Vec<String>,
    hooks: Vec<Hook>,
    basis: BTreeSet<String>,
    limitations: BTreeSet<String>,
}

impl Scope {
    fn unsupported(&mut self) {
        self.activation = Activation::Unsupported;
        self.limitations.insert("unsupported_registration".into());
    }

    fn option(&mut self, key: &str, runner: &str) {
        match (key, runner) {
            ("only", _) => self.focused = true,
            ("skip", _) if self.activation == Activation::Active => {
                self.activation = Activation::InactiveSkip
            }
            ("todo", _) if self.activation == Activation::Active => {
                self.activation = Activation::TodoPending
            }
            ("skip" | "todo", _) => {}
            ("fails", "vitest") | ("expectFailure", "node:test") => {
                self.outcome = ExpectedOutcome::ExpectedFailure
            }
            ("concurrent" | "sequential", "vitest") => {}
            _ => self.unsupported(),
        }
    }

    fn options(
        &mut self,
        options: &oxc_ast::ast::ObjectExpression<'_>,
        runner: &str,
        bindings: &DeclarationBindings,
    ) {
        let mut seen = BTreeSet::new();
        for member in &options.properties {
            let ObjectPropertyKind::ObjectProperty(property) = member else {
                self.unsupported();
                return;
            };
            let Some(key) = property.key.static_name() else {
                self.unsupported();
                return;
            };
            if property.computed
                || property.method
                || property.kind != oxc_ast::ast::PropertyKind::Init
                || !seen.insert(key.clone())
            {
                self.unsupported();
                return;
            }
            if !matches!(
                key.as_ref(),
                "only" | "todo" | "skip" | "fails" | "expectFailure"
            ) {
                continue;
            }
            match &property.value {
                Expression::BooleanLiteral(literal) if literal.value => self.option(&key, runner),
                Expression::BooleanLiteral(_) => {}
                Expression::Identifier(id)
                    if id.name == "undefined" && bindings.unshadowed_undefined(id.span.start) => {}
                Expression::StringLiteral(reason)
                    if runner == "node:test"
                        && matches!(key.as_ref(), "skip" | "todo")
                        && !reason.value.is_empty() =>
                {
                    self.option(&key, runner)
                }
                _ => {
                    if key == "only" {
                        self.unresolved_focus = true;
                    } else if matches!(key.as_ref(), "fails" | "expectFailure") {
                        self.outcome = ExpectedOutcome::Unknown;
                    } else if self.activation == Activation::Active {
                        self.activation = Activation::ConditionalUnknown;
                    }
                    self.limitations.insert(format!("unresolved_option:{key}"));
                }
            }
        }
    }

    fn withhold_context(&mut self) {
        self.limitations.insert("context_use_unresolved".into());
        if self.activation == Activation::Active {
            self.activation = Activation::ConditionalUnknown;
        }
    }
}

#[derive(Clone)]
struct Hook {
    runner: &'static str,
    position: u32,
    may_disable: bool,
}

struct Bound {
    runner: &'static str,
    kind: TestDeclarationRoot,
    table: Cases,
}

#[derive(Clone, Copy)]
enum Cases {
    Ordinary,
    Rows { count: usize, whole: bool },
    Unresolved,
}

impl Scan<'_> {
    fn statements<'a>(&mut self, statements: &'a [Statement<'a>], mut scope: Scope) {
        // A hook supplies scope context, never an observation or a test.
        let reachable = statements.iter().take_while(|stmt| {
            !matches!(
                stmt,
                Statement::ReturnStatement(_) | Statement::ThrowStatement(_)
            )
        });
        for call in reachable.clone().filter_map(statement_call) {
            if let Expression::Identifier(id) = &call.callee
                && self
                    .bindings
                    .uses_file_binding(id.name.as_str(), id.span.start)
                && let Some(import) = self
                    .runners
                    .iter()
                    .find(|i| !i.namespace && i.local == id.name.as_str())
            {
                let runner = match (import.source.as_str(), import.imported.as_deref()) {
                    ("node:test", Some("before" | "beforeEach")) => "node:test",
                    ("vitest", Some("beforeAll" | "beforeEach")) => "vitest",
                    _ => continue,
                };
                let may_disable = call.optional
                    || !self.hooks.contains(call)
                    || call.arguments.first().is_none_or(|arg| {
                        function_body_statements_from_argument(arg).is_none()
                            || context_may_disable(arg, runner, Cases::Ordinary)
                    });
                scope.hooks.push(Hook {
                    runner,
                    position: call.span.start,
                    may_disable,
                });
            }
        }
        for statement in reachable {
            if let Some(call) = statement_call(statement) {
                self.declaration(call, scope.clone());
            } else if may_return(statement, self.source.text()) {
                scope.limitations.insert("conditional_early_return".into());
            }
        }
    }

    fn resolve<'a>(&self, call: &'a CallExpression<'a>, scope: &mut Scope) -> Option<Bound> {
        let (callee, factory) = match &call.callee {
            Expression::CallExpression(factory) => (&factory.callee, Some(factory.as_ref())),
            callee => (callee, None),
        };
        let mut root = callee;
        let mut modifiers = Vec::new();
        while let Expression::StaticMemberExpression(member) = root {
            if member.optional {
                return None;
            }
            modifiers.push(member.property.name.as_str());
            root = &member.object;
        }
        let Expression::Identifier(id) = root else {
            return None;
        };
        let import = self
            .runners
            .iter()
            .find(|i| i.local == id.name.as_str() && !i.namespace)?;
        let runner = match import.source.as_str() {
            "node:test" => "node:test",
            "vitest" => "vitest",
            _ => return None,
        };
        let kind = match import.imported.as_deref() {
            Some("test" | "it") => TestDeclarationRoot::Test,
            Some("default") if runner == "node:test" => TestDeclarationRoot::Test,
            Some("describe" | "suite") => TestDeclarationRoot::Describe,
            _ => return None,
        };
        if call.optional
            || !self
                .bindings
                .uses_file_binding(id.name.as_str(), id.span.start)
            || !self.bindings.active(root, kind)
        {
            return None;
        }
        if scope.runner.is_some_and(|parent| parent != runner) {
            scope.unsupported();
        }
        scope.runner = Some(runner);
        let mut table = Cases::Ordinary;
        if let Some(factory) = factory {
            if runner != "vitest" || factory.optional {
                scope.unsupported();
            } else {
                match (modifiers.first().copied(), factory.arguments.as_slice()) {
                    (Some(mode @ ("skipIf" | "runIf")), [condition]) => {
                        if let Argument::BooleanLiteral(value) = condition {
                            if value.value == (mode == "skipIf") {
                                scope.option("skip", runner);
                            }
                        } else if scope.activation == Activation::Active {
                            scope.activation = Activation::ConditionalUnknown;
                            scope.limitations.insert("unresolved_condition".into());
                        }
                    }
                    (Some(mode @ ("each" | "for")), [rows])
                        if kind == TestDeclarationRoot::Test =>
                    {
                        table = literal_row_count(rows, &self.source).map_or(
                            Cases::Unresolved,
                            |count| Cases::Rows {
                                count,
                                whole: mode == "for",
                            },
                        );
                    }
                    _ => scope.unsupported(),
                }
                if !modifiers.is_empty() {
                    modifiers.remove(0);
                }
            }
        }
        for modifier in modifiers {
            scope.option(modifier, runner);
        }
        Some(Bound {
            runner,
            kind,
            table,
        })
    }

    fn declaration<'a>(&mut self, call: &'a CallExpression<'a>, mut scope: Scope) {
        let Some(bound) = self.resolve(call, &mut scope) else {
            return;
        };
        let runner = bound.runner;
        let Some(first) = call.arguments.first() else {
            return;
        };
        // Node also accepts an unnamed registration with the options first.
        // Its selector remains unresolved even when the option is literal.
        if let Argument::ObjectExpression(options) = first {
            scope.options(options, runner, &self.bindings);
        }
        let Some(name) = title_argument(first, &self.source, call.span.start as usize) else {
            return;
        };
        if !matches!(first, Argument::StringLiteral(_))
            && !matches!(first, Argument::TemplateLiteral(template) if template.single_quasi().is_some())
        {
            scope.limitations.insert("selector_unresolved".into());
        }
        let callback_index = declaration_callback_index(call);
        for (index, argument) in call.arguments.iter().enumerate().skip(1) {
            match argument {
                Argument::ObjectExpression(options) if index <= 2 => {
                    scope.options(options, runner, &self.bindings)
                }
                _ if index == callback_index => {}
                _ => scope.unsupported(),
            }
        }
        if scope.focused {
            scope.basis.insert("focused".into());
        }
        let callback = call.arguments.get(callback_index);
        if matches!(callback, Some(Argument::FunctionExpression(function)) if function.generator) {
            scope.unsupported();
        }
        let body = callback.and_then(function_body_statements_from_argument);
        if bound.kind == TestDeclarationRoot::Describe {
            if let Some(body) = body {
                scope.suites.push(name);
                self.statements(body, scope);
            }
            return;
        }
        if body.is_none() && scope.activation == Activation::Active {
            scope.activation = Activation::NotProven;
            scope.limitations.insert("unresolved_callback".into());
        }
        if let Some(callback) = callback
            && context_may_disable(callback, runner, bound.table)
        {
            scope.withhold_context();
        }
        self.emit(bound, scope, call.span.start, &name, body.is_some());
    }

    fn emit(&mut self, bound: Bound, mut scope: Scope, start: u32, name: &str, callback: bool) {
        let Bound { runner, table, .. } = bound;
        for hook in std::mem::take(&mut scope.hooks) {
            if hook.runner == runner {
                scope.basis.insert(format!("hook:{}", hook.position));
                if hook.may_disable {
                    scope.withhold_context();
                }
            }
        }
        let title = qualified_test_name(&scope.suites, name);
        let count = match table {
            Cases::Ordinary => {
                if !scope.limitations.contains("selector_unresolved") {
                    scope.basis.insert("selector:literal_title".into());
                }
                1
            }
            Cases::Rows { count, .. } => {
                scope.basis.insert("selector:position_only".into());
                count
            }
            Cases::Unresolved => {
                if scope.activation == Activation::Active {
                    scope.activation = Activation::NotProven;
                }
                scope
                    .limitations
                    .insert("generated_identity_unresolved".into());
                1
            }
        };
        for ordinal in 0..count {
            let suffix = if matches!(table, Cases::Rows { .. }) {
                format!("[{ordinal}]")
            } else {
                String::new()
            };
            self.rows.push(TestActivationFactV1 {
                generation: ActivationGeneration::V1,
                identity: TestIdentity {
                    language: output_language_for(self.file),
                    framework: runner.into(),
                    owner: self.profile.owner.clone(),
                    test: format!("{}@{}:{title}{suffix}", normalized_path(self.file), start),
                },
                registration: if scope.activation == Activation::Unsupported {
                    Registration::Unsupported
                } else if !matches!(table, Cases::Ordinary) {
                    Registration::Generated
                } else if !callback {
                    Registration::RegistrationOnly
                } else {
                    Registration::Registered
                },
                selection: if self.profile.only_mode && !scope.focused {
                    if scope.unresolved_focus {
                        Selection::Unknown
                    } else {
                        Selection::Filtered
                    }
                } else {
                    self.profile.file_selection
                },
                activation: scope.activation,
                expected_outcome: scope.outcome,
                certainty: if scope.limitations.is_empty() {
                    FactCertainty::Established
                } else {
                    FactCertainty::Unknown
                },
                currentness: self.profile.currentness,
                basis: scope.basis.clone(),
                limitations: scope.limitations.clone(),
            });
        }
    }
}

/// A context may skip or mark the case pending. Admit direct assertion
/// members only. A computed read, alias, destructured skip or escape keeps
/// ordinary credit withheld. Vitest each rows have no context parameter.
fn context_may_disable(callback: &Argument<'_>, runner: &str, table: Cases) -> bool {
    use oxc_ast::ast::{BindingPattern, IdentifierReference, StaticMemberExpression};
    use oxc_ast_visit::{Visit, walk};
    let index = match table {
        Cases::Ordinary => 0,
        Cases::Rows { whole: true, .. } => 1,
        _ => return false,
    };
    let params = match callback {
        Argument::ArrowFunctionExpression(arrow) => &arrow.params,
        Argument::FunctionExpression(function) => &function.params,
        _ => return false,
    };
    let assertion = if runner == "node:test" {
        "assert"
    } else {
        "expect"
    };
    let mut context = None;
    if let Some(parameter) = params.items.get(index) {
        if parameter.initializer.is_some() {
            return true;
        }
        match &parameter.pattern {
            BindingPattern::BindingIdentifier(id) => context = Some(id.name.as_str()),
            BindingPattern::ObjectPattern(object)
                if object.rest.is_none()
                    && object.properties.iter().all(|property| {
                        !property.computed
                            && property.key.static_name().as_deref() == Some(assertion)
                    }) => {}
            _ => return true,
        }
    } else if params.rest.is_some() {
        return true;
    }

    struct Exposure<'a> {
        context: Option<&'a str>,
        assertion: &'a str,
        found: bool,
    }
    impl<'a> Visit<'a> for Exposure<'_> {
        fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
            self.found = true;
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            self.found |= id.name == "arguments" || Some(id.name.as_str()) == self.context;
        }
        fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
            if member.property.name == self.assertion
                && matches!(&member.object, Expression::Identifier(id) if Some(id.name.as_str()) == self.context)
            {
                return;
            }
            walk::walk_static_member_expression(self, member);
        }
    }
    let mut exposure = Exposure {
        context,
        assertion,
        found: false,
    };
    exposure.visit_argument(callback);
    exposure.found
}

/// Known physical positions, never the interpolated runtime selector.
/// Keep malformed, spread, sparse and oversized lists out of ordinary credit.
fn literal_row_count(argument: &Argument<'_>, source: &SourceText<'_>) -> Option<usize> {
    let Argument::ArrayExpression(array) = argument else {
        return None;
    };
    let count = array.elements.len();
    if count > super::super::table_rows::MAX_TABLE_ROWS {
        return None;
    }
    (array
        .elements
        .iter()
        .all(|item| item.as_expression().is_some_and(is_literal_cell))
        || literal_array_rows(array, source).is_some()
        || object_array_rows(array, source).is_some())
    .then_some(count)
}

#[cfg(test)]
mod tests;
