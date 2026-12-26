//! Input safety for a pass-through instance factory (#21066).
//!
//! A pass-through factory can return the very object the test passed. The
//! input is safe when it cannot satisfy the owner's `instanceof` guard (a
//! primitive or an ordinary object/array literal), or when it is exactly an
//! instance established to inherit the changed member. Everything else is
//! judged from the node, never from a lexical prefix. A small immutable-value
//! environment covers the usual test shapes: direct constants, loops over a
//! literal array, and `forEach` callbacks. An opaque call or unresolved value
//! can yield any object, so it does not receive pass-through credit.

use super::parse::parse_on_worker;
use super::{TypeScriptOwner, TypeScriptTest, bounded_read, read_source_text, source_type_for};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpression, BindingPattern, Expression, ForStatementLeft, Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

/// How an input expression relates to the factory's pass-through guard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputSafety {
    /// Either the guard rejects it, or the passed instance is established not
    /// to override the owner's member.
    Safe,
    /// The value is unresolved, so the fail-closed caller refuses it.
    Unknown,
    /// The value can be an overriding instance.
    Unsafe,
}

impl InputSafety {
    /// A logical or conditional expression can produce either operand.
    fn either(self, other: Self) -> Self {
        use InputSafety::{Safe, Unknown, Unsafe};
        match (self, other) {
            (Unsafe, _) | (_, Unsafe) => Unsafe,
            (Unknown, _) | (_, Unknown) => Unknown,
            (Safe, Safe) => Safe,
        }
    }
}

/// One initializer a binding is known to hold. `OneOf` is the element set of
/// a literal array loop; every element must be safe for the binding to be.
#[derive(Clone, Debug)]
enum InputInitializer {
    Expression(String),
    OneOf(Vec<String>),
}

#[derive(Clone, Debug)]
struct Candidate {
    name: String,
    initializer: InputInitializer,
}

/// Immutable input facts visible in one scan scope, plus the object writes
/// that can make a resolved constant override the owner's member.
#[derive(Clone, Debug, Default)]
pub(super) struct EnvironmentLayer {
    initializers: HashMap<String, InputInitializer>,
    member_writes: HashMap<String, HashSet<Option<String>>>,
    intrinsic_mutations: HashSet<String>,
    intrinsic_namespace_mutated: bool,
    identity_aliases: HashMap<String, HashSet<String>>,
    member_carriers: HashMap<String, HashSet<String>>,
}

/// One test's input facts: the expensive file-level scan shared for the run,
/// plus the small serialized body scan owned by this test. The layers stay
/// separate so a file with many tests is neither reparsed nor copied per test.
struct InputEnvironment {
    file: Option<Rc<EnvironmentLayer>>,
    body: EnvironmentLayer,
}

const UNKNOWN_MUTATION_ROOT: &str = "<unknown-mutation-target>";

impl InputEnvironment {
    fn any_layer(&self, mut predicate: impl FnMut(&EnvironmentLayer) -> bool) -> bool {
        predicate(&self.body) || self.file.as_deref().is_some_and(predicate)
    }

    fn initializer(&self, name: &str) -> Option<&InputInitializer> {
        self.body.initializers.get(name).or_else(|| {
            self.file
                .as_deref()
                .and_then(|layer| layer.initializers.get(name))
        })
    }

    fn writes_can_override(writes: &HashSet<Option<String>>, member_name: &str) -> bool {
        writes.iter().any(|write| {
            write
                .as_deref()
                .is_none_or(|name| name == member_name || name == "__proto__")
        })
    }

    fn bindings_may_alias(&self, left: &str, right: &str) -> bool {
        if left == right {
            return true;
        }
        let mut seen = HashSet::from([left.to_string()]);
        let mut frontier = vec![left.to_string()];
        while let Some(current) = frontier.pop() {
            for targets in [
                Some(&self.body.identity_aliases),
                self.file.as_deref().map(|layer| &layer.identity_aliases),
            ]
            .into_iter()
            .flatten()
            {
                let Some(targets) = targets.get(&current) else {
                    continue;
                };
                for target in targets {
                    if target == right {
                        return true;
                    }
                    if seen.insert(target.clone()) {
                        frontier.push(target.clone());
                    }
                }
            }
        }
        false
    }

    fn carrier_may_carry(&self, carrier: &str, name: &str, seen: &mut HashSet<String>) -> bool {
        if !seen.insert(carrier.to_string()) {
            return false;
        }
        for layer in [Some(&self.body), self.file.as_deref()]
            .into_iter()
            .flatten()
        {
            for (carrier_root, carried_names) in &layer.member_carriers {
                if !self.bindings_may_alias(carrier, carrier_root) {
                    continue;
                }
                for carried in carried_names {
                    if self.bindings_may_alias(carried, name)
                        || self.carrier_may_carry(carried, name, seen)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn mutation_root_may_be(&self, name: &str, root: &str) -> bool {
        root == UNKNOWN_MUTATION_ROOT
            || self.bindings_may_alias(name, root)
            || self.carrier_may_carry(root, name, &mut HashSet::new())
    }

    fn binding_mutation_can_override(&self, name: &str, member_name: &str) -> bool {
        self.any_layer(|layer| {
            layer
                .intrinsic_mutations
                .iter()
                .any(|root| self.mutation_root_may_be(name, root))
                || layer.member_writes.iter().any(|(root, writes)| {
                    self.mutation_root_may_be(name, root)
                        && Self::writes_can_override(writes, member_name)
                })
        })
    }
}

#[derive(Clone, Copy)]
struct InputContext<'a> {
    environment: &'a InputEnvironment,
    member_name: &'a str,
    safe_constructors: &'a [String],
    factories: &'a [(String, Option<usize>)],
}

/// `true` when `argument` cannot be an overriding instance passed through by
/// the factory. `factories` is every owner-factory spelling and pass-through
/// position, so a nested factory call can be judged by its own input.
pub(super) fn input_is_safe(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
    safe_constructors: &[String],
    factories: &[(String, Option<usize>)],
    argument: &str,
) -> bool {
    let environment = input_environment(test, workspace_root);
    let allocator = Allocator::default();
    let Ok(expression) =
        Parser::new(&allocator, argument.trim(), SourceType::ts()).parse_expression()
    else {
        return false;
    };
    let context = InputContext {
        environment: &environment,
        member_name: owner.name.as_str(),
        safe_constructors,
        factories,
    };
    // An opaque call, unresolved identifier or otherwise unknown expression
    // can yield any object. The file-local presence or absence of subclass
    // syntax does not bound that value, so only a resolved safe input keeps
    // credit.
    match expression_safety(&expression, context, 0) {
        InputSafety::Safe => true,
        InputSafety::Unknown | InputSafety::Unsafe => false,
    }
}

fn input_environment(test: &TypeScriptTest, workspace_root: Option<&Path>) -> InputEnvironment {
    // The file scan includes every byte of the test file, so it is memoized
    // for the analysis run. The body scan is intentionally per test: it is the
    // part whose answer differs between registrations in that file.
    let file = super::related_tests::memoized_pass_through_file_environment(
        workspace_root,
        &test.file,
        || {
            let source = workspace_root
                .and_then(|root| {
                    crate::analysis::committed_source::read_source_bytes(root, &test.file)
                        .ok()
                        .flatten()
                })
                .and_then(super::decode_source_bytes)
                .map(bounded_read::normalize_crlf)
                .or_else(|| read_source_text(&test.file));
            source
                .as_deref()
                .and_then(|source| scan_file_environment(&test.file, source))
        },
    );
    let body = scan_body_environment(&test.file, &test.body_text).unwrap_or_default();
    InputEnvironment { file, body }
}

pub(super) fn scan_file_environment(file: &Path, source: &str) -> Option<EnvironmentLayer> {
    let source_owned = source.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut scan = BindingScan::default();
        scan.visit_program(&parsed.program);
        let mut candidates = Vec::new();
        for statement in &parsed.program.body {
            collect_declaration_candidate(statement, source, &mut candidates);
        }
        Some(scan.finish(source_owned, candidates, false))
    })
    .ok()
    .flatten()
}

fn scan_body_environment(file: &Path, source: &str) -> Option<EnvironmentLayer> {
    let source_owned = source.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut scan = BindingScan::default();
        scan.visit_program(&parsed.program);
        let mut candidates = Vec::new();
        for statement in test_callback_statements(&parsed.program.body) {
            collect_declaration_candidate(statement, source, &mut candidates);
            collect_loop_candidates(statement, source, &mut candidates);
        }
        Some(scan.finish(source_owned, candidates, false))
    })
    .ok()
    .flatten()
}

/// Whether any mutation intrinsic in this already parsed module may write an
/// `Object`/`Reflect` namespace object. Class-heritage analysis uses that
/// fact to avoid trusting a freezing intrinsic after the namespace that owns
/// it may have been rewritten. The input facts collected by the scan are not
/// needed here; alias resolution is part of the scan itself.
pub(super) fn mutation_intrinsics_may_write_intrinsic_roots(
    body: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &str,
) -> bool {
    let mut scan = BindingScan::default();
    for statement in body {
        scan.visit_statement(statement);
    }
    scan.finish(source.to_string(), Vec::new(), true)
        .intrinsic_namespace_mutated
}

/// The direct statements of the first function or arrow argument of the first
/// registration call in a serialized test body. Declarations in nested blocks
/// stay unresolved rather than leaking outside their lexical scope.
fn test_callback_statements<'a>(statements: &'a [Statement<'a>]) -> Vec<&'a Statement<'a>> {
    for statement in statements {
        let Statement::ExpressionStatement(expression_statement) = statement else {
            continue;
        };
        let Expression::CallExpression(call) = &expression_statement.expression else {
            continue;
        };
        for argument in &call.arguments {
            match argument {
                Argument::ArrowFunctionExpression(arrow) if !arrow.expression => {
                    return arrow.body.statements.iter().collect();
                }
                Argument::FunctionExpression(function) => {
                    if let Some(body) = &function.body {
                        return body.statements.iter().collect();
                    }
                }
                _ => {}
            }
        }
    }
    Vec::new()
}

fn collect_declaration_candidate(
    statement: &Statement<'_>,
    source: &str,
    candidates: &mut Vec<Candidate>,
) {
    let Statement::VariableDeclaration(declaration) = statement else {
        return;
    };
    if declaration.declare || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const {
        return;
    }
    for declarator in &declaration.declarations {
        let (BindingPattern::BindingIdentifier(identifier), Some(init)) =
            (&declarator.id, &declarator.init)
        else {
            continue;
        };
        candidates.push(Candidate {
            name: identifier.name.to_string(),
            initializer: InputInitializer::Expression(span_text(source, init.span())),
        });
    }
}

/// Collect direct `for (const item of [..])` bindings and literal-array
/// `forEach` / `map` callback parameters under one direct test-body statement.
fn collect_loop_candidates(
    statement: &Statement<'_>,
    source: &str,
    candidates: &mut Vec<Candidate>,
) {
    struct Loops<'s> {
        source: &'s str,
        candidates: Vec<Candidate>,
    }

    impl<'a> Visit<'a> for Loops<'_> {
        fn visit_for_of_statement(&mut self, statement: &oxc_ast::ast::ForOfStatement<'a>) {
            if let ForStatementLeft::VariableDeclaration(declaration) = &statement.left
                && declaration.declarations.len() == 1
                && let Some(declarator) = declaration.declarations.first()
                && let BindingPattern::BindingIdentifier(identifier) = &declarator.id
                && let Expression::ArrayExpression(array) = statement.right.get_inner_expression()
                && let Some(elements) = array_element_texts(array, self.source)
            {
                self.candidates.push(Candidate {
                    name: identifier.name.to_string(),
                    initializer: InputInitializer::OneOf(elements),
                });
            }
            walk::walk_for_of_statement(self, statement);
        }

        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if let Some((array, parameter)) = literal_iteration_callback(call)
                && let Some(elements) = array_element_texts(array, self.source)
            {
                self.candidates.push(Candidate {
                    name: parameter.to_string(),
                    initializer: InputInitializer::OneOf(elements),
                });
            }
            walk::walk_call_expression(self, call);
        }
    }

    let mut visitor = Loops {
        source,
        candidates: Vec::new(),
    };
    visitor.visit_statement(statement);
    candidates.extend(visitor.candidates);
}

fn literal_iteration_callback<'a>(
    call: &'a oxc_ast::ast::CallExpression<'a>,
) -> Option<(&'a ArrayExpression<'a>, &'a str)> {
    let member = call.callee.as_member_expression()?;
    if member
        .static_property_name()
        .is_none_or(|name| !matches!(name, "forEach" | "map" | "filter" | "some" | "every"))
    {
        return None;
    }
    let Expression::ArrayExpression(array) = member.object().get_inner_expression() else {
        return None;
    };
    let callback = call.arguments.first()?;
    let params = match callback {
        Argument::ArrowFunctionExpression(arrow) => &arrow.params,
        Argument::FunctionExpression(function) => &function.params,
        _ => return None,
    };
    let first = params.items.first()?;
    if first.initializer.is_some() {
        return None;
    }
    let BindingPattern::BindingIdentifier(identifier) = &first.pattern else {
        return None;
    };
    Some((array, identifier.name.as_str()))
}

fn array_element_texts(array: &ArrayExpression<'_>, source: &str) -> Option<Vec<String>> {
    if array.elements.is_empty() {
        return None;
    }
    array
        .elements
        .iter()
        .map(|element| {
            element
                .as_expression()
                .map(|expression| span_text(source, expression.span()))
        })
        .collect()
}

/// The object root a mutation intrinsic writes, or a wildcard when a spread
/// means the target cannot be spelled. A statically spread array still uses
/// its first element when that element names an object root.
fn mutation_target_root_name(argument: &Argument<'_>) -> Option<String> {
    if let Argument::SpreadElement(spread) = argument {
        return Some(spread_mutation_target_root_name(&spread.argument));
    }
    argument
        .as_expression()
        .and_then(|expression| super::owners::member_root_name(expression))
        .map(str::to_string)
}

fn spread_mutation_target_root_name(expression: &Expression<'_>) -> String {
    if let Expression::ArrayExpression(array) = transparent_expression(expression)
        && let Some(target) = array
            .elements
            .first()
            .and_then(|element| element.as_expression())
        && let Some(root) = super::owners::member_root_name(target)
    {
        return root.to_string();
    }
    UNKNOWN_MUTATION_ROOT.to_string()
}

fn apply_mutation_target_root_name(argument: &Argument<'_>) -> Option<String> {
    if let Argument::SpreadElement(_) = argument {
        return Some(UNKNOWN_MUTATION_ROOT.to_string());
    }
    argument
        .as_expression()
        .map(|expression| spread_mutation_target_root_name(expression))
}

fn higher_order_function_reads(function: &Expression<'_>) -> (Vec<String>, Vec<String>) {
    let (_, namespace_reads) = expression_binding_reads(function);
    let intrinsic_reads = match transparent_expression(function) {
        Expression::Identifier(identifier) => vec![identifier.name.to_string()],
        _ => Vec::new(),
    };
    (intrinsic_reads, namespace_reads)
}

/// A mutation intrinsic invoked through `call`/`apply`, or a bound intrinsic
/// invoked immediately. Direct namespace reads and function-value aliases are
/// resolved separately later: a namespace-shaped `Reflect.get` alias must not
/// become a mutation merely because it reads `Reflect`.
fn higher_order_mutation_invocation(
    call: &oxc_ast::ast::CallExpression<'_>,
) -> Option<(Vec<String>, Vec<String>, String)> {
    let callee = call.callee.get_inner_expression();
    if let Some((function, Some(method))) = member_access_parts(callee) {
        let (intrinsic_reads, namespace_reads) = higher_order_function_reads(function);
        if !intrinsic_reads.is_empty() || !namespace_reads.is_empty() {
            let root = match method.as_str() {
                "call" => call.arguments.get(1).and_then(mutation_target_root_name),
                "apply" => call
                    .arguments
                    .get(1)
                    .and_then(apply_mutation_target_root_name),
                _ => None,
            };
            if let Some(root) = root {
                return Some((intrinsic_reads, namespace_reads, root));
            }
        }
    }

    if let Expression::CallExpression(binding_call) = transparent_expression(callee) {
        let bind_callee = binding_call.callee.get_inner_expression();
        if let Some((function, Some(method))) = member_access_parts(bind_callee)
            && method == "bind"
        {
            let (intrinsic_reads, namespace_reads) = higher_order_function_reads(function);
            if (!intrinsic_reads.is_empty() || !namespace_reads.is_empty())
                && let Some(root) = call.arguments.first().and_then(mutation_target_root_name)
            {
                return Some((intrinsic_reads, namespace_reads, root));
            }
        }
    }
    None
}

#[derive(Default)]
struct BindingScan {
    bindings: HashMap<String, usize>,
    writes: HashSet<String>,
    member_writes: HashMap<String, HashSet<Option<String>>>,
    intrinsic_mutations: HashSet<String>,
    potential_intrinsic_mutations: Vec<(String, String)>,
    potential_namespace_intrinsic_mutations: Vec<(Vec<String>, Option<String>, String)>,
    potential_higher_order_intrinsic_mutations: Vec<(Vec<String>, Vec<String>, String)>,
    destructured_intrinsic_candidates: Vec<(String, String, String)>,
    /// Names introduced through object/array destructuring rather than an
    /// exact identifier binding. Their container projections are opaque:
    /// when the source may be a mutation namespace, the projected value may
    /// carry one of that namespace's mutation intrinsics.
    destructured_bindings: HashSet<String>,
    identity_aliases: HashMap<String, HashSet<String>>,
    member_value_reads: Vec<(String, Vec<String>)>,
    binding_expression_spans: HashMap<String, Vec<(u32, u32)>>,
}

impl BindingScan {
    fn finish(
        self,
        source: String,
        candidates: Vec<Candidate>,
        resolve_direct_mutation_roots: bool,
    ) -> EnvironmentLayer {
        let BindingScan {
            bindings,
            writes,
            member_writes,
            intrinsic_mutations,
            potential_intrinsic_mutations,
            potential_namespace_intrinsic_mutations,
            potential_higher_order_intrinsic_mutations,
            destructured_intrinsic_candidates,
            destructured_bindings,
            identity_aliases,
            member_value_reads,
            binding_expression_spans,
        } = self;
        let mut initializers = HashMap::new();
        for candidate in candidates {
            if bindings.get(&candidate.name).copied() == Some(1)
                && !writes.contains(&candidate.name)
            {
                initializers.insert(candidate.name, candidate.initializer);
            }
        }
        let binding_expressions: HashMap<String, Vec<String>> = binding_expression_spans
            .into_iter()
            .map(|(name, spans)| {
                (
                    name,
                    spans
                        .into_iter()
                        .map(|(start, end)| {
                            source
                                .get(start as usize..end as usize)
                                .unwrap_or_default()
                                .to_string()
                        })
                        .collect(),
                )
            })
            .collect();
        let needs_mutation_binding_resolution = !destructured_intrinsic_candidates.is_empty()
            || !potential_namespace_intrinsic_mutations.is_empty()
            || !potential_higher_order_intrinsic_mutations.is_empty()
            || (resolve_direct_mutation_roots && !intrinsic_mutations.is_empty())
            || potential_intrinsic_mutations
                .iter()
                .any(|(callee, _)| binding_expressions.contains_key(callee));
        let (namespace_bindings, mut intrinsic_bindings) = if needs_mutation_binding_resolution {
            mutation_binding_sets(&binding_expressions, &destructured_bindings)
        } else {
            (HashSet::new(), HashSet::new())
        };
        for (local, object, method) in destructured_intrinsic_candidates {
            if mutation_method_name(&method) && namespace_bindings.contains(&object) {
                intrinsic_bindings.insert(local);
            }
        }
        loop {
            let newly_resolved: Vec<String> = identity_aliases
                .iter()
                .filter(|(name, targets)| {
                    !intrinsic_bindings.contains(*name)
                        && targets
                            .iter()
                            .any(|target| intrinsic_bindings.contains(target))
                })
                .map(|(name, _)| name.clone())
                .collect();
            if newly_resolved.is_empty() {
                break;
            }
            intrinsic_bindings.extend(newly_resolved);
        }
        let mut intrinsic_mutations = intrinsic_mutations;
        for (callee, root) in potential_intrinsic_mutations {
            if intrinsic_bindings.contains(&callee) {
                intrinsic_mutations.insert(root);
            }
        }
        for (object_reads, method, root) in potential_namespace_intrinsic_mutations {
            if method.as_deref().is_none_or(mutation_method_name)
                && object_reads
                    .iter()
                    .any(|object| namespace_bindings.contains(object))
            {
                intrinsic_mutations.insert(root);
            }
        }
        for (intrinsic_reads, namespace_reads, root) in potential_higher_order_intrinsic_mutations {
            if intrinsic_reads
                .iter()
                .any(|object| intrinsic_bindings.contains(object))
                || namespace_reads
                    .iter()
                    .any(|object| namespace_bindings.contains(object))
            {
                intrinsic_mutations.insert(root);
            }
        }
        let intrinsic_namespace_mutated = intrinsic_mutations.iter().any(|root| {
            root == UNKNOWN_MUTATION_ROOT
                || root == "Object"
                || root == "Reflect"
                || namespace_bindings.contains(root)
        });
        let mut member_carriers: HashMap<String, HashSet<String>> = HashMap::new();
        for (root, reads) in member_value_reads {
            member_carriers.entry(root).or_default().extend(reads);
        }
        EnvironmentLayer {
            initializers,
            member_writes,
            intrinsic_mutations,
            intrinsic_namespace_mutated,
            identity_aliases,
            member_carriers,
        }
    }

    fn record_member_write(&mut self, object: &Expression<'_>, key: Option<String>) {
        if let Some(root) = super::owners::member_root_name(object) {
            self.member_writes
                .entry(root.to_string())
                .or_default()
                .insert(key);
        }
    }

    fn record_unknown_member_write(&mut self, expression: &Expression<'_>) {
        self.record_member_write(expression, None);
    }

    fn record_destructured_intrinsic_candidates(
        &mut self,
        pattern: &oxc_ast::ast::ObjectPattern<'_>,
        object: &str,
    ) {
        for property in &pattern.properties {
            let Some(key) = property.key.static_name() else {
                continue;
            };
            if !mutation_method_name(key.as_ref()) {
                continue;
            }
            let value = match &property.value {
                BindingPattern::AssignmentPattern(default) => &default.left,
                value => value,
            };
            if let BindingPattern::BindingIdentifier(identifier) = value {
                self.destructured_intrinsic_candidates.push((
                    identifier.name.to_string(),
                    object.to_string(),
                    key.as_ref().to_string(),
                ));
            }
        }
    }

    /// Remember every value a binding may hold. Stable constant resolution is
    /// deliberately narrower; these broad facts exist so a mutation through a
    /// local alias cannot escape the object-identity check merely because the
    /// alias is mutable or assigned after its declaration.
    fn record_binding_value(&mut self, name: &str, expression: &Expression<'_>) {
        let span = expression.span();
        self.binding_expression_spans
            .entry(name.to_string())
            .or_default()
            .push((span.start, span.end));
    }

    fn record_binding_expression(&mut self, name: &str, expression: &Expression<'_>) {
        self.record_binding_value(name, expression);
        if let Expression::Identifier(target) = transparent_expression(expression) {
            self.identity_aliases
                .entry(name.to_string())
                .or_default()
                .insert(target.name.to_string());
            self.identity_aliases
                .entry(target.name.to_string())
                .or_default()
                .insert(name.to_string());
        }
    }
}

impl<'a> Visit<'a> for BindingScan {
    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        *self
            .bindings
            .entry(identifier.name.to_string())
            .or_insert(0) += 1;
    }

    fn visit_variable_declarator(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            if let Some(name) = super::owners::binding_identifier_name(&declarator.id) {
                self.record_binding_expression(name, init);
            } else {
                for name in super::owners::binding_pattern_names(&declarator.id) {
                    self.destructured_bindings.insert(name.clone());
                    self.record_binding_value(&name, init);
                }
            }
            if let BindingPattern::ObjectPattern(pattern) = &declarator.id
                && let Expression::Identifier(object) = transparent_expression(init)
            {
                self.record_destructured_intrinsic_candidates(pattern, object.name.as_str());
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &oxc_ast::ast::AssignmentExpression<'a>) {
        if assignment.operator.is_assign() || assignment.operator.is_logical() {
            if let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(identifier) =
                &assignment.left
            {
                self.record_binding_expression(identifier.name.as_str(), &assignment.right);
            } else {
                for name in super::owners::assignment_target_names(&assignment.left) {
                    self.destructured_bindings.insert(name.clone());
                    self.record_binding_value(&name, &assignment.right);
                }
            }
            for root in super::owners::assignment_target_member_root_names(&assignment.left) {
                self.record_binding_value(&root, &assignment.right);
                self.member_value_reads
                    .push((root, expression_identifier_reads(&assignment.right)));
            }
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if let Some((intrinsic_reads, namespace_reads, root)) =
            higher_order_mutation_invocation(call)
        {
            self.potential_higher_order_intrinsic_mutations.push((
                intrinsic_reads,
                namespace_reads,
                root,
            ));
        }
        let callee = call.callee.get_inner_expression();
        if let Some(root) = call.arguments.first().and_then(mutation_target_root_name) {
            if is_mutation_intrinsic_expression(callee) {
                self.intrinsic_mutations.insert(root);
            } else if let Expression::Identifier(identifier) = callee {
                self.potential_intrinsic_mutations
                    .push((identifier.name.to_string(), root));
            } else if let Some((object_reads, method)) = mutation_member_access(callee)
                && method.as_deref().is_none_or(mutation_method_name)
            {
                self.potential_namespace_intrinsic_mutations
                    .push((object_reads, method, root));
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_simple_assignment_target(
        &mut self,
        target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
    ) {
        use oxc_ast::ast::SimpleAssignmentTarget as Target;
        match target {
            Target::AssignmentTargetIdentifier(identifier) => {
                self.writes.insert(identifier.name.to_string());
            }
            Target::StaticMemberExpression(member) => {
                self.record_member_write(&member.object, Some(member.property.name.to_string()));
            }
            Target::ComputedMemberExpression(member) => {
                let key = member.static_property_name().map(|name| name.to_string());
                self.record_member_write(&member.object, key);
            }
            Target::TSAsExpression(wrapped) => {
                self.record_unknown_member_write(&wrapped.expression);
            }
            Target::TSSatisfiesExpression(wrapped) => {
                self.record_unknown_member_write(&wrapped.expression);
            }
            Target::TSNonNullExpression(wrapped) => {
                self.record_unknown_member_write(&wrapped.expression);
            }
            Target::TSTypeAssertion(wrapped) => {
                self.record_unknown_member_write(&wrapped.expression);
            }
            _ => {
                if let Some(Expression::Identifier(identifier)) = target
                    .get_expression()
                    .map(Expression::get_inner_expression)
                {
                    self.writes.insert(identifier.name.to_string());
                }
            }
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        target: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.writes.insert(target.binding.name.to_string());
        walk::walk_assignment_target_property_identifier(self, target);
    }
}

const MUTATION_INTRINSICS: [(&str, &str); 7] = [
    ("Object", "assign"),
    ("Object", "defineProperty"),
    ("Object", "defineProperties"),
    ("Object", "setPrototypeOf"),
    ("Reflect", "set"),
    ("Reflect", "defineProperty"),
    ("Reflect", "setPrototypeOf"),
];

fn is_mutation_intrinsic_expression(expression: &Expression<'_>) -> bool {
    MUTATION_INTRINSICS
        .iter()
        .any(|(object, method)| expression.is_specific_member_access(object, method))
}

fn expression_identifier_reads(expression: &Expression<'_>) -> Vec<String> {
    #[derive(Default)]
    struct Visitor {
        identifiers: Vec<String>,
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_identifier_reference(
            &mut self,
            identifier: &oxc_ast::ast::IdentifierReference<'a>,
        ) {
            self.identifiers.push(identifier.name.to_string());
        }
    }

    let mut visitor = Visitor::default();
    visitor.visit_expression(expression);
    visitor.identifiers
}

fn member_access_parts<'a>(
    expression: &'a Expression<'a>,
) -> Option<(&'a Expression<'a>, Option<String>)> {
    match transparent_expression(expression) {
        Expression::StaticMemberExpression(member) => {
            Some((&member.object, Some(member.property.name.to_string())))
        }
        Expression::ComputedMemberExpression(member) => Some((
            &member.object,
            member.static_property_name().map(|name| name.to_string()),
        )),
        Expression::ChainExpression(chain) => match &chain.expression {
            oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                Some((&member.object, Some(member.property.name.to_string())))
            }
            oxc_ast::ast::ChainElement::ComputedMemberExpression(member) => Some((
                &member.object,
                member.static_property_name().map(|name| name.to_string()),
            )),
            _ => None,
        },
        _ => None,
    }
}

/// The identifiers read while reaching the object of a member access, plus
/// its statically spelled property. A dynamic computed property is `None`:
/// on a namespace-capable object it may name a mutation intrinsic, so the
/// fail-closed scan treats it as mutation capability rather than guessing.
fn mutation_member_access(expression: &Expression<'_>) -> Option<(Vec<String>, Option<String>)> {
    let (object, method) = member_access_parts(expression)?;
    Some((expression_identifier_reads(object), method))
}

fn mutation_method_name(name: &str) -> bool {
    MUTATION_INTRINSICS
        .iter()
        .any(|(_, method)| *method == name)
}

#[derive(Clone, Debug)]
enum BindingValue {
    Identifier(String),
    MutationMethod {
        object_reads: Vec<String>,
    },
    Reads {
        identifiers: Vec<String>,
        mutation_objects: Vec<String>,
    },
    Unparseable,
    Other,
}

fn expression_binding_reads(expression: &Expression<'_>) -> (Vec<String>, Vec<String>) {
    #[derive(Default)]
    struct Visitor {
        identifiers: Vec<String>,
        mutation_objects: Vec<String>,
    }

    impl Visitor {
        fn record_mutation_object(&mut self, object: &Expression<'_>, method: Option<&str>) {
            if method.is_some_and(|method| !mutation_method_name(method)) {
                return;
            }
            self.mutation_objects
                .extend(expression_identifier_reads(object));
        }
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_identifier_reference(
            &mut self,
            identifier: &oxc_ast::ast::IdentifierReference<'a>,
        ) {
            self.identifiers.push(identifier.name.to_string());
        }

        fn visit_static_member_expression(
            &mut self,
            member: &oxc_ast::ast::StaticMemberExpression<'a>,
        ) {
            self.record_mutation_object(&member.object, Some(member.property.name.as_str()));
            walk::walk_static_member_expression(self, member);
        }

        fn visit_computed_member_expression(
            &mut self,
            member: &oxc_ast::ast::ComputedMemberExpression<'a>,
        ) {
            let method = member.static_property_name().map(|name| name.to_string());
            self.record_mutation_object(&member.object, method.as_deref());
            walk::walk_computed_member_expression(self, member);
        }
    }

    let mut visitor = Visitor::default();
    visitor.visit_expression(expression);
    (visitor.identifiers, visitor.mutation_objects)
}

/// Parse one possible binding value once. Exact namespace/mutation aliases are
/// retained; every other expression contributes the identifiers it reads, so a
/// destructuring container can still propagate capability conservatively.
fn binding_value(text: &str) -> BindingValue {
    let allocator = Allocator::default();
    let Ok(expression) = Parser::new(&allocator, text.trim(), SourceType::ts()).parse_expression()
    else {
        return BindingValue::Unparseable;
    };
    let inner = transparent_expression(&expression);
    if let Expression::Identifier(identifier) = inner {
        return BindingValue::Identifier(identifier.name.to_string());
    }
    if let Some((object_reads, method)) = mutation_member_access(inner)
        && method.as_deref().is_none_or(mutation_method_name)
    {
        return BindingValue::MutationMethod { object_reads };
    }
    let (identifiers, mutation_objects) = expression_binding_reads(inner);
    if identifiers.is_empty() && mutation_objects.is_empty() {
        BindingValue::Other
    } else {
        BindingValue::Reads {
            identifiers,
            mutation_objects,
        }
    }
}

/// Resolve the bindings that may be the `Object`/`Reflect` namespaces or one
/// of their mutation intrinsics. Every distinct initializer text is parsed
/// once, then both answers grow to a fixed point. Repeating one name in many tests
/// therefore costs once per initializer in the file rather than once per call
/// times every same-named binding. Unparseable values and shadowed intrinsic
/// roots stay fail-closed.
fn mutation_binding_sets(
    binding_expressions: &HashMap<String, Vec<String>>,
    destructured_bindings: &HashSet<String>,
) -> (HashSet<String>, HashSet<String>) {
    let mut parsed_values: HashMap<&str, BindingValue> = HashMap::new();
    let parsed: HashMap<&str, Vec<BindingValue>> = binding_expressions
        .iter()
        .map(|(name, expressions)| {
            (
                name.as_str(),
                expressions
                    .iter()
                    .map(|expression| {
                        parsed_values
                            .entry(expression.as_str())
                            .or_insert_with(|| binding_value(expression))
                            .clone()
                    })
                    .collect(),
            )
        })
        .collect();
    let mut namespace_bindings: HashSet<String> = [
        "Object".to_string(),
        "Reflect".to_string(),
        "globalThis".to_string(),
    ]
    .into_iter()
    .collect();
    let mut intrinsic_bindings = HashSet::new();
    loop {
        let new_namespaces: Vec<String> = parsed
            .iter()
            .filter(|(name, values)| {
                !namespace_bindings.contains(**name)
                    && values.iter().any(|value| match value {
                        BindingValue::Identifier(target) => namespace_bindings.contains(target),
                        BindingValue::Reads { identifiers, .. } => identifiers
                            .iter()
                            .any(|identifier| namespace_bindings.contains(identifier)),
                        BindingValue::Unparseable => true,
                        BindingValue::MutationMethod { .. } | BindingValue::Other => false,
                    })
            })
            .map(|(name, _)| (*name).to_string())
            .collect();
        let new_intrinsics: Vec<String> = parsed
            .iter()
            .filter(|(name, values)| {
                !intrinsic_bindings.contains(**name)
                    && values.iter().any(|value| match value {
                        BindingValue::Identifier(target) => {
                            intrinsic_bindings.contains(target)
                                || (destructured_bindings.contains(**name)
                                    && namespace_bindings.contains(target))
                        }
                        BindingValue::MutationMethod { object_reads } => object_reads
                            .iter()
                            .any(|object| namespace_bindings.contains(object)),
                        BindingValue::Reads {
                            identifiers,
                            mutation_objects,
                        } => {
                            identifiers
                                .iter()
                                .any(|identifier| intrinsic_bindings.contains(identifier))
                                || mutation_objects
                                    .iter()
                                    .any(|object| namespace_bindings.contains(object))
                                || (destructured_bindings.contains(**name)
                                    && identifiers
                                        .iter()
                                        .any(|identifier| namespace_bindings.contains(identifier)))
                        }
                        BindingValue::Unparseable => true,
                        BindingValue::Other => false,
                    })
            })
            .map(|(name, _)| (*name).to_string())
            .collect();
        if new_namespaces.is_empty() && new_intrinsics.is_empty() {
            break;
        }
        namespace_bindings.extend(new_namespaces);
        intrinsic_bindings.extend(new_intrinsics);
    }
    (namespace_bindings, intrinsic_bindings)
}

fn expression_safety(
    expression: &Expression<'_>,
    context: InputContext<'_>,
    depth: usize,
) -> InputSafety {
    if depth >= 8 {
        return InputSafety::Unknown;
    }
    match transparent_expression(expression) {
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::TemplateLiteral(_)
        | Expression::UnaryExpression(_)
        | Expression::BinaryExpression(_) => InputSafety::Safe,
        Expression::ArrayExpression(_) => InputSafety::Safe,
        Expression::ObjectExpression(object) => {
            if object.properties.iter().any(|property| match property {
                // Spread copies own data properties; it does not install the
                // source object's prototype on the literal.
                oxc_ast::ast::ObjectPropertyKind::SpreadProperty(_) => false,
                oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property) => {
                    !property.computed
                        && property
                            .key
                            .static_name()
                            .is_some_and(|name| name.as_ref() == "__proto__")
                }
            }) {
                InputSafety::Unknown
            } else {
                InputSafety::Safe
            }
        }
        Expression::Identifier(identifier) if identifier.name == "undefined" => InputSafety::Safe,
        Expression::Identifier(identifier) => {
            initializer_safety(identifier.name.as_str(), context, depth + 1)
        }
        Expression::NewExpression(new) => {
            if constructor_expression_name(&new.callee).is_some_and(|constructor| {
                context
                    .safe_constructors
                    .iter()
                    .any(|safe| safe == &constructor)
            }) {
                InputSafety::Safe
            } else {
                InputSafety::Unsafe
            }
        }
        Expression::CallExpression(call) => call_expression_safety(call, context, depth + 1),
        Expression::LogicalExpression(logical) => expression_safety(
            &logical.left,
            context,
            depth + 1,
        )
        .either(expression_safety(&logical.right, context, depth + 1)),
        Expression::ConditionalExpression(conditional) => {
            expression_safety(&conditional.consequent, context, depth + 1).either(
                expression_safety(&conditional.alternate, context, depth + 1),
            )
        }
        Expression::SequenceExpression(sequence) => sequence
            .expressions
            .last()
            .map_or(InputSafety::Unknown, |last| {
                expression_safety(last, context, depth + 1)
            }),
        Expression::AssignmentExpression(assignment)
            if assignment.operator == oxc_ast::ast::AssignmentOperator::Assign =>
        {
            expression_safety(&assignment.right, context, depth + 1)
        }
        _ => InputSafety::Unknown,
    }
}

fn initializer_safety(name: &str, context: InputContext<'_>, depth: usize) -> InputSafety {
    if context
        .environment
        .binding_mutation_can_override(name, context.member_name)
    {
        return InputSafety::Unsafe;
    }
    let Some(initializer) = context.environment.initializer(name) else {
        return InputSafety::Unknown;
    };
    if depth >= 8 {
        return InputSafety::Unknown;
    }
    match initializer {
        InputInitializer::Expression(text) => expression_text_safety(text, context, depth + 1),
        InputInitializer::OneOf(texts) => texts.iter().fold(InputSafety::Safe, |combined, text| {
            combined.either(expression_text_safety(text, context, depth + 1))
        }),
    }
}

fn expression_text_safety(text: &str, context: InputContext<'_>, depth: usize) -> InputSafety {
    if depth >= 8 {
        return InputSafety::Unknown;
    }
    let allocator = Allocator::default();
    let Ok(expression) = Parser::new(&allocator, text.trim(), SourceType::ts()).parse_expression()
    else {
        return InputSafety::Unknown;
    };
    expression_safety(&expression, context, depth + 1)
}

fn call_expression_safety(
    call: &oxc_ast::ast::CallExpression<'_>,
    context: InputContext<'_>,
    depth: usize,
) -> InputSafety {
    let callee = call.callee.get_inner_expression();
    if [
        ("Object", "create"),
        ("Object", "assign"),
        ("Object", "setPrototypeOf"),
    ]
    .iter()
    .any(|(object, method)| callee.is_specific_member_access(object, method))
    {
        return InputSafety::Unsafe;
    }
    let Some(name) = expression_path_name(callee) else {
        return InputSafety::Unknown;
    };
    let Some((_, parameter)) = context
        .factories
        .iter()
        .find(|(spelling, _)| spelling == &name)
    else {
        return InputSafety::Unknown;
    };
    let Some(parameter) = *parameter else {
        return InputSafety::Safe;
    };
    if call
        .arguments
        .iter()
        .take(parameter + 1)
        .any(|argument| argument.as_expression().is_none())
    {
        return InputSafety::Unsafe;
    }
    let Some(argument) = call
        .arguments
        .get(parameter)
        .and_then(|argument| argument.as_expression())
    else {
        return InputSafety::Safe;
    };
    expression_safety(argument, context, depth + 1)
}

/// Strip wrappers that do not change the runtime value. `await` is not
/// transparent here: a constructed instance can be thenable.
fn transparent_expression<'a>(mut expression: &'a Expression<'a>) -> &'a Expression<'a> {
    loop {
        expression = match expression {
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSTypeAssertion(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            other => return other,
        };
    }
}

fn constructor_expression_name(expression: &Expression<'_>) -> Option<String> {
    expression_path_name(expression.get_inner_expression())
}

fn expression_path_name(expression: &Expression<'_>) -> Option<String> {
    match expression.get_inner_expression() {
        Expression::Identifier(identifier) => Some(identifier.name.to_string()),
        Expression::StaticMemberExpression(member) => Some(format!(
            "{}.{}",
            expression_path_name(&member.object)?,
            member.property.name
        )),
        Expression::ComputedMemberExpression(member) => {
            let key = member.static_property_name()?;
            Some(format!(
                "{}.{}",
                expression_path_name(&member.object)?,
                key.as_str()
            ))
        }
        _ => None,
    }
}

fn span_text(source: &str, span: oxc_span::Span) -> String {
    source
        .get(span.start as usize..span.end as usize)
        .unwrap_or_default()
        .to_string()
}
