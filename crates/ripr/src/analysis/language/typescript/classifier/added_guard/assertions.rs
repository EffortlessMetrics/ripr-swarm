//! Exact rows for #21930. Preserve the callback's execution order and
//! scope. Only a direct call at a known other input can justify editing
//! the input in an existing assertion.

use super::bindings::Target;
use super::*;
use std::ops::RangeInclusive;

/// The same assertion text can observe two different constants or results
/// in separate tests. Expanded registrations can also share a line.
pub(super) type TestKey = (PathBuf, usize, String);

pub(super) fn key(test: &TypeScriptTest) -> TestKey {
    (test.file.clone(), test.line, test.body_text.clone())
}

pub(super) fn trusted(candidate: TypeScriptRelatedCandidate<'_>) -> bool {
    candidate.owner_path() == TypeScriptOwnerPathDisposition::TrustedOwnerPath
        && candidate.relation.uses_oracle()
        && candidate.test.assertion_admission == TypeScriptAssertionAdmission::Recognized
        && candidate.test.mocks_in_file.is_empty()
}

#[derive(Default)]
pub(super) struct Setup {
    // One parse per related file, shared across the changed module's owners.
    by_file: BTreeMap<PathBuf, Option<TestModule>>,
    constants: BTreeMap<String, BTreeSet<String>>,
}

impl Setup {
    pub(super) fn allows(&self, test: &TypeScriptTest) -> bool {
        matches!(self.by_file.get(&test.file), Some(Some(module)) if module.allows(test))
    }

    pub(super) fn read(
        &mut self,
        candidate: TypeScriptRelatedCandidate<'_>,
        sources: &std::collections::HashMap<String, &String>,
        owner: &TypeScriptOwner,
        target: Option<&Target>,
        alias_map: Option<&TsAliasMap>,
        root: &Path,
    ) -> Option<Checks> {
        let test = candidate.test;
        if !trusted(candidate) || test.assertions.is_empty() {
            return None;
        }
        let module = self
            .by_file
            .entry(test.file.clone())
            .or_insert_with(|| {
                let src = sources.get(&normalized_path(&test.file))?;
                test_module(test, src)
            })
            .as_ref()?;
        if !module.allows(test) {
            return None;
        }
        let names = match target {
            Some(Target::Instance(_)) => {
                let receivers =
                    related_tests::method_call_receivers(test, owner, alias_map, Some(root))?;
                receivers
                    .constructors
                    .into_iter()
                    .map(|name| format!("new {name}().{}", owner.name))
                    .collect()
            }
            Some(Target::Property(property)) => {
                if !related_tests::object_property_entry_called(
                    test,
                    owner,
                    property,
                    alias_map,
                    Some(root),
                ) {
                    return None;
                }
                test.imports_in_file
                    .iter()
                    .filter(|import| {
                        !import.namespace
                            && import.imported.as_deref() == Some(&owner.name)
                            && !related_tests::enclosing_scope_shadows(test, &import.local)
                            && related_tests::import_source_matches_owner(
                                import,
                                &test.file,
                                owner,
                                alias_map,
                                Some(root),
                            )
                    })
                    .map(|import| format!("{}.{}", import.local, property))
                    .collect()
            }
            _ => {
                let locals = if owner.exported_as_default {
                    related_tests::default_import_locals(test, owner, alias_map, Some(root), true)
                } else {
                    named_import_owner_locals(test, owner, alias_map, Some(root))
                };
                locals
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<String>>()
            }
        };
        if names.is_empty() {
            return None;
        }
        let mut checks = direct_checks(test, names)?;
        // A helper can forward to the changed declaration from a
        // different module. Only allow a second imported function
        // when its implementation independently rules that out.
        if checks.direct && target.is_none() {
            let mut independent = BTreeSet::new();
            for import in &test.imports_in_file {
                if checks.owners.contains(&import.local)
                    || matches!(
                        import.source.as_str(),
                        "vitest" | "@jest/globals" | "bun:test" | "node:test"
                    )
                    || !module.usage.used(&import.local)
                {
                    continue;
                }
                if import.namespace
                    || related_tests::enclosing_scope_shadows(test, &import.local)
                    || !bindings::constant_import(
                        import,
                        &test.file,
                        sources,
                        alias_map,
                        root,
                        &mut self.constants,
                    )
                {
                    checks.direct = false;
                    break;
                }
                independent.insert(&import.local);
            }
            checks.direct &= checks
                .calls
                .iter()
                .all(|call| call.owner || independent.contains(&call.local));
        }
        Some(checks)
    }
}

const GLOBAL_OBJECTS: [&str; 4] = ["globalThis", "global", "window", "self"];

fn hook_bindings(imports: &[TypeScriptImport]) -> (BTreeMap<String, Hook>, Vec<String>) {
    let names = imports
        .iter()
        .filter_map(|import| {
            let kind = hook_kind(import.imported.as_deref()?)?;
            Some((import.local.clone(), kind))
        })
        .collect();
    let runners = imports
        .iter()
        .filter(|import| import.namespace && admission::models_runner_source(&import.source))
        .map(|import| import.local.clone())
        .chain(GLOBAL_OBJECTS.map(String::from))
        .collect();
    (names, runners)
}

/// Hooks registered by a runner setup module can run before every test
/// governed by its configuration, even when the module mocks nothing.
pub(in super::super::super) fn setup_may_block(
    imports: &[TypeScriptImport],
    body: &[Statement<'_>],
) -> bool {
    let (names, runners) = hook_bindings(imports);
    let mut usage = HookUse {
        names: &names,
        runners: &runners,
        found: false,
    };
    for statement in body {
        if !matches!(statement, Statement::ImportDeclaration(_)) {
            usage.visit_statement(statement);
        }
    }
    usage.found
}

// A setup hook in this suite or an enclosing suite may skip the test or
// fail first. Registration order is irrelevant. Leave sibling suites alone.
fn test_module(test: &TypeScriptTest, source: &str) -> Option<TestModule> {
    let (names, runners) = hook_bindings(&test.imports_in_file);
    parse_on_worker(&test.file, source, move |file, text, arena| {
        let tree = Parser::new(arena, text, source_type_for(file)).parse();
        if tree.panicked || !tree.errors.is_empty() {
            return None;
        }
        let mut scan = Hooks {
            names,
            runners,
            source: SourceText::new(text),
            ranges: Vec::new(),
        };
        scan.suite(&tree.program.body);
        let mut usage = Usage::default();
        usage.visit_program(&tree.program);
        Some(TestModule {
            blocked: scan.ranges,
            usage,
        })
    })
    .ok()
    .flatten()
}

struct TestModule {
    blocked: Vec<RangeInclusive<usize>>,
    usage: Usage,
}

impl TestModule {
    fn allows(&self, test: &TypeScriptTest) -> bool {
        !self.blocked.iter().any(|range| range.contains(&test.line))
    }
}

/// A bare call with a known number can exclude a duplicate. Reading
/// the function as a value can feed an alias in a different test,
/// even when that test never appeared among the related rows.
#[derive(Default)]
struct Usage {
    escaped: BTreeSet<String>,
    inputs: BTreeMap<String, BTreeSet<u64>>,
}

impl Usage {
    fn used(&self, name: &str) -> bool {
        self.escaped.contains(name) || self.inputs.contains_key(name)
    }
}

impl<'a> Visit<'a> for Usage {
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        self.escaped.insert(id.name.to_string());
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if let Expression::Identifier(id) = call.callee.get_inner_expression()
            && !call.optional
            && let [arg] = call.arguments.as_slice()
            && let Some(input) = arg.as_expression().and_then(scalar)
        {
            // For withholding advice only, -0 repeats 0.
            let bits = if input == 0.0 { 0 } else { input.to_bits() };
            self.inputs
                .entry(id.name.to_string())
                .or_default()
                .insert(bits);
            return;
        }
        walk::walk_call_expression(self, call);
    }
}

#[derive(Clone, Copy)]
enum Hook {
    Before,
    Around,
}

fn hook_kind(name: &str) -> Option<Hook> {
    match name {
        "beforeEach" | "beforeAll" | "before" => Some(Hook::Before),
        "aroundEach" | "aroundAll" => Some(Hook::Around),
        _ => None,
    }
}

struct Hooks<'s> {
    names: BTreeMap<String, Hook>,
    runners: Vec<String>,
    source: SourceText<'s>,
    ranges: Vec<RangeInclusive<usize>>,
}

impl Hooks<'_> {
    fn suite<'a>(&mut self, statements: &'a [Statement<'a>]) {
        let mut blocked = false;
        for statement in statements {
            if let Some((_, children)) =
                tests_extract::describe_body_from_statement(statement, &self.source, None)
            {
                self.suite(children);
            } else if !matches!(statement, Statement::ImportDeclaration(_)) {
                let mut usage = HookUse {
                    names: &self.names,
                    runners: &self.runners,
                    found: false,
                };
                usage.visit_statement(statement);
                blocked |= usage.found;
            }
        }
        if blocked && let (Some(first), Some(last)) = (statements.first(), statements.last()) {
            let start = self.source.line_for_offset(first.span().start as usize);
            let end = self.source.line_for_offset(last.span().end as usize);
            self.ranges.push(start..=end);
        }
    }
}

/// A hook can be captured as a value or registered in a conditional, a
/// helper or an initializer. An empty before hook is inert. Even an
/// empty around hook prevents the test from running without a call to run.
struct HookUse<'s> {
    names: &'s BTreeMap<String, Hook>,
    runners: &'s [String],
    found: bool,
}

impl HookUse<'_> {
    fn runner(&self, expr: &Expression<'_>) -> bool {
        match expr.get_inner_expression() {
            Expression::Identifier(id) => self.runners.iter().any(|v| v == id.name.as_str()),
            Expression::AwaitExpression(wait) => matches!(
                wait.argument.get_inner_expression(),
                Expression::ImportExpression(import)
                    if import.options.is_none()
                        && (matches!(import.source.get_inner_expression(), Expression::Identifier(_))
                            || setup_file_mocks::literal_text(&import.source)
                                .is_some_and(|name| admission::models_runner_source(&name)))
            ),
            _ => false,
        }
    }

    fn hook(&self, name: &str) -> Option<Hook> {
        self.names.get(name).copied().or_else(|| hook_kind(name))
    }

    // Reading globalThis.global can pass the runner itself to an alias.
    fn may_capture_hook(&self, key: &str, runner: bool) -> bool {
        self.hook(key).is_some() || (runner && GLOBAL_OBJECTS.contains(&key))
    }
}

impl<'a> Visit<'a> for HookUse<'_> {
    fn visit_import_expression(&mut self, import: &oxc_ast::ast::ImportExpression<'a>) {
        // An awaited runner namespace can escape through a local alias
        // just like a static namespace import.
        // A computed path may resolve to the runner too. A directly
        // destructured, known non-hook property is handled separately.
        self.found |= setup_file_mocks::literal_text(&import.source)
            .is_none_or(|name| admission::models_runner_source(&name));
        walk::walk_import_expression(self, import);
    }

    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        // Passing the runner itself to another expression can register
        // a hook through an alias, assignment pattern or Reflect.get.
        self.found |= self.hook(id.name.as_str()).is_some()
            || self.runners.iter().any(|runner| runner == id.name.as_str());
    }

    fn visit_variable_declarator(&mut self, decl: &oxc_ast::ast::VariableDeclarator<'a>) {
        // A destructuring read of known, unrelated bindings such as
        // { expect } is not an escape of the runner namespace.
        if let Some(init) = &decl.init
            && self.runner(init)
            && let BindingPattern::ObjectPattern(pattern) = &decl.id
            && pattern.rest.is_none()
            && pattern.properties.iter().all(|p| {
                p.key
                    .static_name()
                    .is_some_and(|name| !self.may_capture_hook(&name, true))
            })
        {
            self.visit_binding_pattern(&decl.id);
            return;
        }
        walk::walk_variable_declarator(self, decl);
    }

    fn visit_static_member_expression(
        &mut self,
        member: &oxc_ast::ast::StaticMemberExpression<'a>,
    ) {
        let runner = self.runner(&member.object);
        self.found |= self.may_capture_hook(member.property.name.as_str(), runner);
        if !runner {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_computed_member_expression(
        &mut self,
        member: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        if let Some(key) = setup_file_mocks::literal_text(&member.expression) {
            let runner = self.runner(&member.object);
            self.found |= self.may_capture_hook(&key, runner);
            if runner {
                return;
            }
        }
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        use oxc_ast::ast::Argument;
        if let Expression::Identifier(id) = call.callee.get_inner_expression()
            && matches!(self.hook(id.name.as_str()), Some(Hook::Before))
            && match call.arguments.as_slice() {
                [Argument::ArrowFunctionExpression(f)] => {
                    f.params.items.is_empty() && f.body.statements.is_empty()
                }
                [Argument::FunctionExpression(f)] => {
                    f.params.items.is_empty()
                        && f.body
                            .as_ref()
                            .is_some_and(|body| body.statements.is_empty())
                }
                _ => false,
            }
        {
            return;
        }
        walk::walk_call_expression(self, call);
    }
}

struct Check {
    local: String,
    owner: bool,
    input: Vec<u64>,
    awaited: bool,
    expected: f64,
}

pub(super) struct Checks {
    owners: Vec<String>,
    direct: bool,
    calls: Vec<Check>,
}

impl Checks {
    pub(super) fn inputs(&self) -> impl Iterator<Item = Vec<u64>> + '_ {
        self.calls
            .iter()
            .filter(|call| call.owner)
            .map(|call| call.input.clone())
    }

    pub(super) fn misses(
        &self,
        example: i64,
        setup: &Setup,
        test: &TypeScriptTest,
        pairs: &BTreeMap<Vec<u64>, (f64, f64)>,
    ) -> bool {
        let Some(Some(module)) = setup.by_file.get(&test.file) else {
            return false;
        };
        self.direct
            && self.calls.first().is_some_and(|call| call.owner)
            // A failed earlier check can mask a later separating call.
            // Only passing, unchanged calls establish a missing input.
            && self.calls.iter().filter(|call| call.owner).all(|call| {
                pairs.get(&call.input).is_some_and(|&(old, new)| {
                    old.to_bits() == call.expected.to_bits() && new.to_bits() == call.expected.to_bits()
                })
            })
            && self.owners.iter().all(|name| {
                !module.usage.escaped.contains(name)
                    && !module
                        .usage
                        .inputs
                        .get(name)
                        .is_some_and(|inputs| inputs.contains(&(example as f64).to_bits()))
            })
    }

    pub(super) fn observer(
        self,
        pairs: &BTreeMap<Vec<u64>, (f64, f64)>,
        sync: bool,
    ) -> Option<usize> {
        for (index, call) in self.calls.iter().enumerate() {
            if !call.owner || call.awaited == sync {
                return None;
            }
            let &(old, new) = pairs.get(&call.input)?;
            let matches = |value: f64| call.expected.to_bits() == value.to_bits();
            if !old.partial_cmp(&new)?.is_eq() {
                return (matches(old) || matches(new)).then_some(index);
            }
            // Earlier checks must pass on both sides. Opposite signed
            // zeros alone never count as a separating observation.
            if !matches(old) || !matches(new) {
                return None;
            }
        }
        None
    }
}

/// Only a straight-line prefix of immutable numeric inputs or whole calls
/// can feed an assertion. Keep the parsed Number, including signed zero.
#[derive(Default)]
struct Locals {
    inputs: BTreeMap<String, f64>,
    results: BTreeMap<String, (String, Vec<u64>)>,
    read: BTreeSet<String>,
}

impl Locals {
    fn call(&mut self, expr: &Expression<'_>) -> Option<(String, Vec<u64>)> {
        let Expression::CallExpression(call) = expr.without_parentheses() else {
            return None;
        };
        if call.optional {
            return None;
        }
        let name = match call.callee.without_parentheses() {
            Expression::Identifier(local) => local.name.to_string(),
            Expression::StaticMemberExpression(member)
                if !member.optional && self.inputs.is_empty() && self.results.is_empty() =>
            {
                let receiver = match &member.object {
                    Expression::Identifier(id) => id.name.to_string(),
                    Expression::NewExpression(new) if new.arguments.is_empty() => {
                        let Expression::Identifier(id) = &new.callee else {
                            return None;
                        };
                        format!("new {}()", id.name)
                    }
                    _ => return None,
                };
                format!("{receiver}.{}", member.property.name)
            }
            _ => return None,
        };
        if self.inputs.contains_key(&name) || self.results.contains_key(&name) {
            return None;
        }
        let mut values = Vec::new();
        for arg in &call.arguments {
            let input = match arg.as_expression()?.get_inner_expression() {
                Expression::Identifier(variable) => {
                    self.read.insert(variable.name.to_string());
                    *self.inputs.get(variable.name.as_str())?
                }
                value => scalar(value)?,
            };
            values.push(input.to_bits());
        }
        Some((name, values))
    }

    fn bind(&mut self, stmt: &Statement<'_>, owners: &[String]) -> Option<()> {
        let Statement::VariableDeclaration(decl) = stmt else {
            return None;
        };
        let [binding] = decl.declarations.as_slice() else {
            return None;
        };
        let BindingPattern::BindingIdentifier(id) = &binding.id else {
            return None;
        };
        let name = id.name.as_str();
        if decl.kind != oxc_ast::ast::VariableDeclarationKind::Const
            || name == "expect"
            || owners.iter().any(|owner| owner == name)
            || self.inputs.contains_key(name)
            || self.results.contains_key(name)
        {
            return None;
        }
        let expr = binding.init.as_ref()?;
        if let Some(input) = scalar(expr) {
            self.inputs.insert(name.to_owned(), input);
        } else {
            let (callee, input) = self.call(expr)?;
            if !owners.contains(&callee) {
                return None;
            }
            self.results.insert(name.to_owned(), (callee, input));
        }
        Some(())
    }

    fn observed(&mut self, expr: &Expression<'_>) -> Option<(String, Vec<u64>)> {
        if let Expression::Identifier(local) = expr.get_inner_expression() {
            self.read.insert(local.name.to_string());
            return self.results.get(local.name.as_str()).cloned();
        }
        self.call(expr)
    }
}

fn awaited_body<'s, 'a>(stmt: &'s Statement<'a>) -> Option<&'s [Statement<'a>]> {
    let Statement::ExpressionStatement(stmt) = stmt else {
        return None;
    };
    let Expression::CallExpression(call) = &stmt.expression else {
        return None;
    };
    let [_, oxc_ast::ast::Argument::ArrowFunctionExpression(callback)] = call.arguments.as_slice()
    else {
        return None;
    };
    let Expression::Identifier(id) = &call.callee else {
        return None;
    };
    (matches!(id.name.as_str(), "it" | "test")
        && callback.r#async
        && callback.params.items.is_empty()
        && callback.params.rest.is_none())
    .then_some(callback.body.statements.as_slice())
}

fn direct_checks(test: &TypeScriptTest, owners: Vec<String>) -> Option<Checks> {
    let checks = test
        .assertions
        .iter()
        .map(|check| {
            if check.oracle_kind != OracleKind::ExactValue
                || check.oracle_strength != OracleStrength::Strong
                || !matches!(check.matcher.as_str(), "toBe" | "toEqual" | "toStrictEqual")
                || check.has_dynamic_matcher_arg
                || check.mock_payload.is_some()
                || check.error_payload.is_some()
            {
                return None;
            }
            Some((
                check.matcher.clone(),
                check.observed_expression.clone()?,
                check.expected_value_or_variant.clone()?,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    parse_on_worker(&test.file, &test.body_text, move |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [registration] = parsed.program.body.as_slice() else {
            return None;
        };
        let body = helper_inline::test_callback_body(registration)
            .or_else(|| awaited_body(registration))?;
        let (bindings, statements) = body.split_at(body.len().checked_sub(checks.len())?);
        let mut locals = Locals::default();
        for stmt in bindings {
            locals.bind(stmt, &owners)?;
        }
        let mut calls = Vec::new();
        for (statement, (matcher, observed, expected)) in statements.iter().zip(checks) {
            let (actual, value) = getter_query_guard::assertion(statement, &[&matcher])?;
            if observed != actual.span().source_text(text)
                || expected != value.span().source_text(text)
            {
                return None;
            }
            let (actual, awaited) = match actual {
                Expression::AwaitExpression(expr) => (&expr.argument, true),
                expr => (expr, false),
            };
            let (local, input) = locals.observed(actual)?;
            calls.push(Check {
                owner: owners.contains(&local),
                local,
                input,
                awaited,
                expected: scalar(value)?,
            });
        }
        if locals.read.len() != bindings.len() {
            return None;
        }
        Some(Checks {
            owners,
            direct: bindings.is_empty()
                && calls
                    .iter()
                    .all(|call| !call.awaited && call.input.len() == 1),
            calls,
        })
    })
    .ok()
    .flatten()
}
