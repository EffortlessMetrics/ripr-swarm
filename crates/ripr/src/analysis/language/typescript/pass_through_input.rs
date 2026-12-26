//! Input safety for a pass-through instance factory (#21066).
//!
//! A pass-through factory can return the very object the test passed. The
//! input is safe when it cannot satisfy the owner's `instanceof` guard (a
//! primitive or an ordinary object/array literal), or when it is exactly an
//! instance established to inherit the changed member. Everything else is
//! judged from the node, never from a lexical prefix. A small immutable-value
//! environment covers the usual test shapes: direct constants, loops over a
//! literal array, and `forEach` callbacks. A resolved object keeps credit only
//! while its identity is confined to exact aliases, pass-through factory
//! outputs, directly observed member projections, direct method calls, or
//! established read-only intrinsics; any other call, construction, assignment,
//! container, return, throw, yield or tagged template fails closed. Constructor,
//! prototype, `__proto__` and dynamic member projections expose mutable
//! prototype capability and are never ordinary reads. Positive intrinsics
//! require an exact `Object`/`Reflect` origin; lookalike members, rewrites,
//! member-installed mutation carriers, namespace value escapes, or a runtime
//! import besides the owner module and test runner withhold that trust.
//! Dynamic code (`eval`, `Function` or `with`), including a computed global or
//! string-literal dynamic-constructor spelling, can mutate an input or the
//! intrinsic namespaces outside visible syntax, so its presence also fails
//! closed. An opaque call or unresolved value can yield any object, so it does
//! not receive pass-through credit.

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
use std::path::{Component, Path, PathBuf};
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
    intrinsic_read_intrinsics_uncertain: bool,
    dynamic_code: bool,
    identity_aliases: HashMap<String, HashSet<String>>,
    escaped_bindings: HashSet<String>,
    factory_output_bindings: HashSet<String>,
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

    fn mutation_root_may_be(&self, name: &str, root: &str) -> bool {
        root == UNKNOWN_MUTATION_ROOT || self.bindings_may_alias(name, root)
    }

    fn binding_escapes(&self, name: &str) -> bool {
        self.any_layer(|layer| {
            layer
                .escaped_bindings
                .iter()
                .any(|escaped| self.bindings_may_alias(escaped, name))
        })
    }

    /// Whether any bound pass-through factory output is written or escapes.
    /// Inline inputs have no local input binding whose aliases can carry that
    /// fact back to the argument, so they share this deliberately conservative
    /// file/body fact; an unrelated compromised output can withhold credit,
    /// never grant it.
    fn factory_output_compromised(&self, member_name: &str) -> bool {
        self.any_layer(|layer| {
            layer.factory_output_bindings.iter().any(|output| {
                self.binding_escapes(output)
                    || self.binding_mutation_can_override(output, member_name)
            })
        })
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
    let environment = input_environment(test, owner, workspace_root, factories);
    let allocator = Allocator::default();
    let Ok(expression) =
        Parser::new(&allocator, argument.trim(), SourceType::ts()).parse_expression()
    else {
        return false;
    };
    if environment.any_layer(|layer| layer.dynamic_code) {
        return false;
    }
    let context = InputContext {
        environment: &environment,
        member_name: owner.name.as_str(),
        safe_constructors,
        factories,
    };
    // An opaque call, unresolved identifier or otherwise unknown expression
    // can yield any object. The file-local presence or absence of subclass
    // syntax does not bound that value, so only a resolved safe input keeps
    // credit. A fresh inline instance has no input binding through which a
    // later write to the pass-through output can reach it, so those inputs
    // also refuse when any bound factory output in the same environment is
    // compromised. That is conservative across independent tests but never
    // credits a mutated output identity.
    match expression_safety(&expression, context, 0) {
        InputSafety::Safe => {
            !(object_constructing_expression(&expression)
                && environment.factory_output_compromised(owner.name.as_str()))
        }
        InputSafety::Unknown | InputSafety::Unsafe => false,
    }
}

fn input_environment(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
    factories: &[(String, Option<usize>)],
) -> InputEnvironment {
    // The file scan includes every byte of the test file, so it is memoized
    // for the analysis run. The body scan is intentionally per test: it is the
    // part whose answer differs between registrations in that file.
    let file = super::related_tests::memoized_pass_through_file_environment(
        workspace_root,
        &test.file,
        &owner.file,
        factories,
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
            source.as_deref().and_then(|source| {
                scan_file_environment_with_factories(
                    &test.file,
                    source,
                    Some(&owner.file),
                    factories,
                )
            })
        },
    );
    let body = scan_body_environment(&test.file, &test.body_text, Some(&owner.file), factories)
        .unwrap_or_default();
    InputEnvironment { file, body }
}

#[cfg(test)]
pub(super) fn scan_file_environment(file: &Path, source: &str) -> Option<EnvironmentLayer> {
    scan_file_environment_with_factories(file, source, None, &[])
}

fn scan_file_environment_with_factories(
    file: &Path,
    source: &str,
    owner_file: Option<&Path>,
    factories: &[(String, Option<usize>)],
) -> Option<EnvironmentLayer> {
    let source_owned = source.to_string();
    let factories = factories.to_vec();
    let owner_file = owner_file.map(Path::to_path_buf);
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut scan = BindingScan::for_input(file, owner_file.as_deref(), &factories);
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

fn scan_body_environment(
    file: &Path,
    source: &str,
    owner_file: Option<&Path>,
    factories: &[(String, Option<usize>)],
) -> Option<EnvironmentLayer> {
    let source_owned = source.to_string();
    let factories = factories.to_vec();
    let owner_file = owner_file.map(Path::to_path_buf);
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut scan = BindingScan::for_input(file, owner_file.as_deref(), &factories);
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
pub(super) fn intrinsic_roots_may_be_rewritten(
    body: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &str,
) -> bool {
    let mut scan = BindingScan::default();
    for statement in body {
        scan.visit_statement(statement);
    }
    let layer = scan.finish(source.to_string(), Vec::new(), true);
    layer.intrinsic_read_intrinsics_uncertain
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

/// A call whose callee cannot be classified until local namespace and
/// non-mutating intrinsic aliases are resolved. The argument identity reads
/// are escapes unless the callee is one of the established read-only
/// intrinsics below.
#[derive(Clone, Debug)]
enum DeferredCallee {
    Binding(String),
    Member {
        exact_object: Option<String>,
        method: Option<String>,
    },
    Opaque,
}

#[derive(Clone, Debug)]
struct DeferredCallEscape {
    callee: DeferredCallee,
    argument_reads: Vec<String>,
}

/// Destructured names whose projection may carry unknown namespace
/// capability. A statically named non-mutating intrinsic (`keys`, `freeze`,
/// and the other read-only entries) is precise: it is not treated as a
/// possible mutation intrinsic merely because it came from a destructuring.
/// Dynamic keys, rest projections, arrays and nested containers stay opaque.
fn opaque_destructured_binding_names(pattern: &BindingPattern<'_>) -> Vec<String> {
    match pattern {
        BindingPattern::ObjectPattern(object) => {
            let mut names = Vec::new();
            for property in &object.properties {
                let precise_read_only = property
                    .key
                    .static_name()
                    .is_some_and(|key| nonmutating_method_name(key.as_ref()));
                if !precise_read_only {
                    names.extend(super::owners::binding_pattern_names(&property.value));
                }
            }
            if let Some(rest) = &object.rest {
                names.extend(super::owners::binding_pattern_names(&rest.argument));
            }
            names
        }
        BindingPattern::AssignmentPattern(assignment) => {
            opaque_destructured_binding_names(&assignment.left)
        }
        BindingPattern::BindingIdentifier(_) | BindingPattern::ArrayPattern(_) => {
            super::owners::binding_pattern_names(pattern)
        }
    }
}

fn object_pattern_is_plain_read(pattern: &oxc_ast::ast::ObjectPattern<'_>) -> bool {
    pattern.rest.is_none()
        && pattern.properties.iter().all(|property| {
            property
                .key
                .static_name()
                .is_some_and(|key| !sensitive_member_projection_name(key.as_ref()))
        })
}

/// Identifier spellings that can construct or invoke dynamic code. Property
/// and binding spellings are included with references: once the capability is
/// installed or aliased, the call that uses it need not name the intrinsic.
pub(super) fn dynamic_code_name(name: &str) -> bool {
    matches!(name, "eval" | "Function")
}

/// Computed access can spell dynamic-code capability without exposing the
/// identifier to the reference scan (`globalThis["eval"]`). Any computed
/// access on a global object is opaque because the key need not be static;
/// elsewhere the static dynamic-constructor spellings are enough to refuse.
pub(super) fn computed_member_dynamic_code_access(
    member: &oxc_ast::ast::ComputedMemberExpression<'_>,
) -> bool {
    member
        .static_property_name()
        .is_some_and(|name| matches!(name.as_ref(), "eval" | "Function" | "constructor"))
        || super::owners::member_root_name(&member.object)
            .is_some_and(|root| matches!(root, "globalThis" | "window" | "self"))
}

fn normalized_lexical_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if !normalized.pop() => normalized.push(".."),
            Component::ParentDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn path_with_extension_variants(path: &Path) -> Vec<PathBuf> {
    const EXTENSIONS: [&str; 6] = ["ts", "tsx", "js", "jsx", "mts", "cts"];
    let mut variants = vec![path.to_path_buf()];
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        for replacement in EXTENSIONS {
            if replacement != extension {
                variants.push(path.with_extension(replacement));
            }
        }
    } else {
        for extension in EXTENSIONS {
            variants.push(path.with_extension(extension));
        }
        for extension in EXTENSIONS {
            variants.push(path.join("index").with_extension(extension));
        }
    }
    variants
}

/// Whether a runtime import specifier resolves lexically to the owner module
/// under test. TypeScript tests often omit the extension or use the runtime
/// `.js` spelling for a `.ts` source, so extension variants are accepted.
fn import_targets_owner_module(
    test_file: &Path,
    owner_file: Option<&Path>,
    specifier: &str,
) -> bool {
    let Some(owner_file) = owner_file else {
        return false;
    };
    if !specifier.starts_with('.') {
        return false;
    }
    let base = test_file.parent().unwrap_or_else(|| Path::new(""));
    let imported = normalized_lexical_path(&base.join(specifier));
    let owner = normalized_lexical_path(owner_file);
    path_with_extension_variants(&imported)
        .iter()
        .any(|candidate| candidate == &owner)
}

pub(super) fn test_runner_module(specifier: &str) -> bool {
    matches!(
        specifier,
        "vitest" | "@jest/globals" | "jest" | "node:test" | "ava" | "mocha" | "tap" | "uvu"
    )
}

/// Runtime module evaluation can rewrite intrinsics before the test body or
/// constructor runs. Type-only imports erase to nothing; the owner module and
/// test runner are the narrow established exceptions.
fn import_makes_intrinsics_uncertain(
    test_file: &Path,
    owner_file: Option<&Path>,
    import: &oxc_ast::ast::ImportDeclaration<'_>,
) -> bool {
    if import.import_kind.is_type() {
        return false;
    }
    let specifier = import.source.value.as_str();
    if import
        .specifiers
        .as_ref()
        .is_none_or(|specifiers| specifiers.is_empty())
    {
        return true;
    }
    !test_runner_module(specifier) && !import_targets_owner_module(test_file, owner_file, specifier)
}

#[derive(Default)]
struct BindingScan {
    bindings: HashMap<String, usize>,
    writes: HashSet<String>,
    member_writes: HashMap<String, HashSet<Option<String>>>,
    deleted_member_projections: Vec<(Option<String>, Option<String>)>,
    intrinsic_mutations: HashSet<String>,
    potential_intrinsic_mutations: Vec<(String, String)>,
    potential_namespace_intrinsic_mutations: Vec<(Vec<String>, Option<String>, String)>,
    potential_higher_order_intrinsic_mutations: Vec<(Vec<String>, Vec<String>, String)>,
    destructured_intrinsic_candidates: Vec<(String, String, String)>,
    potential_read_intrinsic_candidates: Vec<(String, String, String)>,
    /// Names introduced through object/array destructuring rather than an
    /// exact identifier binding. Their container projections are opaque:
    /// when the source may be a mutation namespace, the projected value may
    /// carry one of that namespace's mutation intrinsics.
    destructured_bindings: HashSet<String>,
    identity_aliases: HashMap<String, HashSet<String>>,
    exact_identifier_aliases: HashMap<String, HashSet<String>>,
    binding_expression_spans: HashMap<String, Vec<(u32, u32)>>,
    escaped_bindings: HashSet<String>,
    deferred_call_escapes: Vec<DeferredCallEscape>,
    assertion_spans: Vec<(u32, u32)>,
    member_receiver_uses: Vec<(String, (u32, u32))>,
    factory_spellings: Vec<(String, Option<usize>)>,
    factory_output_bindings: HashSet<String>,
    dynamic_code: bool,
    imports_uncertain: bool,
    scan_imports: bool,
    test_file: PathBuf,
    owner_file: Option<PathBuf>,
    directly_observed_receiver_spans: HashSet<(u32, u32)>,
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
            deleted_member_projections,
            intrinsic_mutations,
            potential_intrinsic_mutations,
            potential_namespace_intrinsic_mutations,
            potential_higher_order_intrinsic_mutations,
            destructured_intrinsic_candidates,
            potential_read_intrinsic_candidates,
            destructured_bindings,
            identity_aliases,
            exact_identifier_aliases,
            binding_expression_spans,
            mut escaped_bindings,
            deferred_call_escapes,
            assertion_spans,
            member_receiver_uses,
            factory_spellings: _,
            factory_output_bindings,
            dynamic_code,
            imports_uncertain,
            scan_imports: _,
            test_file: _,
            owner_file: _,
            directly_observed_receiver_spans,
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
            || !potential_read_intrinsic_candidates.is_empty()
            || !deferred_call_escapes.is_empty()
            || !potential_namespace_intrinsic_mutations.is_empty()
            || !potential_higher_order_intrinsic_mutations.is_empty()
            || (resolve_direct_mutation_roots && !intrinsic_mutations.is_empty())
            || potential_intrinsic_mutations
                .iter()
                .any(|(callee, _)| binding_expressions.contains_key(callee));
        let (mut namespace_bindings, mut intrinsic_bindings) = if needs_mutation_binding_resolution
        {
            mutation_binding_sets(&binding_expressions, &destructured_bindings)
        } else {
            (HashSet::new(), HashSet::new())
        };
        // A runtime binding of an intrinsic root means the apparent namespace
        // spelling is not the global intrinsic object. Nested/type-only false
        // positives only withhold credit; trusting the shadow would grant it.
        for root in ["Object", "Reflect", "globalThis"] {
            if bindings.contains_key(root) {
                namespace_bindings.remove(root);
            }
        }
        for (local, object, method) in destructured_intrinsic_candidates {
            if mutation_method_name(&method) && namespace_bindings.contains(&object) {
                intrinsic_bindings.insert(local);
            }
        }
        propagate_capability_aliases(&mut intrinsic_bindings, &identity_aliases);

        // Positive read-only trust needs an exact origin, not the broad
        // may-be-namespace set used for mutation detection. Exact namespaces
        // therefore grow only through whole-object identifier aliases; an
        // object literal that merely contains `Object.keys` is not `Object`,
        // and neither is a member carrier installed by assignment.
        let exact_namespace_bindings =
            exact_intrinsic_namespaces(&bindings, &writes, &exact_identifier_aliases);
        let mut read_intrinsic_bindings = HashSet::new();
        for (local, object, method) in potential_read_intrinsic_candidates {
            if nonmutating_method_name(&method)
                && exact_namespace_bindings.contains(&object)
                && bindings.get(&local).copied() == Some(1)
                && !writes.contains(&local)
            {
                read_intrinsic_bindings.insert(local);
            }
        }
        propagate_exact_aliases(
            &mut read_intrinsic_bindings,
            &bindings,
            &writes,
            &exact_identifier_aliases,
        );

        let mut intrinsic_mutations = intrinsic_mutations;
        for (callee, root) in potential_intrinsic_mutations {
            if intrinsic_bindings.contains(&callee) {
                intrinsic_mutations.insert(root);
            }
        }
        for (object_reads, method, root) in potential_namespace_intrinsic_mutations {
            let namespace_method = method.as_deref().is_none_or(mutation_method_name)
                && object_reads
                    .iter()
                    .any(|object| namespace_bindings.contains(object));
            // A member assignment such as `ns.write = Reflect.set` records
            // mutation capability on the carrier root. Any later method call
            // through that carrier may be the installed intrinsic even when
            // the method spelling itself (`write`) is not an intrinsic name.
            let carried_intrinsic = object_reads
                .iter()
                .any(|object| intrinsic_bindings.contains(object));
            if namespace_method || carried_intrinsic {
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
        // A write or delete of a read-only or namespace-named member through
        // any object spelling is enough to distrust that member file-wide. The
        // target does not need to resolve to the namespace: a helper parameter
        // or object carrier can be the namespace once the root is passed in.
        let namespace_read_intrinsics_rewritten = intrinsic_namespace_mutated
            || member_writes.values().any(|writes| {
                writes.iter().any(|write| {
                    write.as_deref().is_none_or(|name| {
                        matches!(name, "__proto__" | "Object" | "Reflect")
                            || nonmutating_method_name(name)
                    })
                })
            })
            || deleted_member_projections.iter().any(|(_, key)| {
                key.as_deref()
                    .is_none_or(|name| name == "__proto__" || nonmutating_method_name(name))
            })
            || exact_namespace_bindings
                .iter()
                .any(|name| writes.contains(name))
            || read_intrinsic_bindings
                .iter()
                .any(|name| writes.contains(name));

        let mut read_only_argument_reads = Vec::new();
        for escape in deferred_call_escapes {
            let established_read_only = !(namespace_read_intrinsics_rewritten || imports_uncertain)
                && match escape.callee {
                    DeferredCallee::Binding(name) => read_intrinsic_bindings.contains(&name),
                    DeferredCallee::Member {
                        exact_object,
                        method,
                    } => {
                        method.as_deref().is_some_and(nonmutating_method_name)
                            && exact_object
                                .as_deref()
                                .is_some_and(|object| exact_namespace_bindings.contains(object))
                    }
                    DeferredCallee::Opaque => false,
                };
            if established_read_only {
                read_only_argument_reads.extend(escape.argument_reads);
            } else {
                escaped_bindings.extend(escape.argument_reads);
            }
        }

        // Passing or storing an intrinsic namespace itself outside a trusted
        // read-only position can install or rewrite its members through a
        // carrier whose shape is not visible here. Once that happens anywhere
        // in the scan scope, apparently read-only calls in the same scope are
        // no longer established either.
        let intrinsic_namespace_value_escapes = escaped_bindings
            .iter()
            .any(|name| exact_namespace_bindings.contains(name));
        if intrinsic_namespace_value_escapes {
            escaped_bindings.extend(read_only_argument_reads);
        }
        let intrinsic_read_intrinsics_uncertain = dynamic_code
            || imports_uncertain
            || namespace_read_intrinsics_rewritten
            || intrinsic_namespace_value_escapes;
        for (name, span) in member_receiver_uses {
            let observed = directly_observed_receiver_spans.contains(&span)
                || assertion_spans
                    .iter()
                    .any(|(start, end)| span.0 >= *start && span.1 <= *end);
            if !observed {
                escaped_bindings.insert(name);
            }
        }

        EnvironmentLayer {
            initializers,
            member_writes,
            intrinsic_mutations,
            intrinsic_read_intrinsics_uncertain,
            dynamic_code,
            identity_aliases,
            escaped_bindings,
            factory_output_bindings,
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
            let value = match &property.value {
                BindingPattern::AssignmentPattern(default) => &default.left,
                value => value,
            };
            if let BindingPattern::BindingIdentifier(identifier) = value {
                if mutation_method_name(key.as_ref()) {
                    self.destructured_intrinsic_candidates.push((
                        identifier.name.to_string(),
                        object.to_string(),
                        key.as_ref().to_string(),
                    ));
                } else if nonmutating_method_name(key.as_ref()) {
                    self.potential_read_intrinsic_candidates.push((
                        identifier.name.to_string(),
                        object.to_string(),
                        key.as_ref().to_string(),
                    ));
                }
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

    fn for_input(
        file: &Path,
        owner_file: Option<&Path>,
        factories: &[(String, Option<usize>)],
    ) -> Self {
        Self {
            factory_spellings: factories.to_vec(),
            scan_imports: true,
            test_file: file.to_path_buf(),
            owner_file: owner_file.map(Path::to_path_buf),
            ..Self::default()
        }
    }

    fn record_identity_alias(&mut self, name: &str, target: &str) {
        self.identity_aliases
            .entry(name.to_string())
            .or_default()
            .insert(target.to_string());
        self.identity_aliases
            .entry(target.to_string())
            .or_default()
            .insert(name.to_string());
    }

    fn record_exact_identifier_alias(&mut self, name: &str, target: &str) {
        self.exact_identifier_aliases
            .entry(name.to_string())
            .or_default()
            .insert(target.to_string());
        self.exact_identifier_aliases
            .entry(target.to_string())
            .or_default()
            .insert(name.to_string());
    }

    fn record_binding_expression(&mut self, name: &str, expression: &Expression<'_>) {
        self.record_binding_value(name, expression);
        if let Expression::Identifier(target) = transparent_expression(expression) {
            self.record_identity_alias(name, target.name.as_str());
            self.record_exact_identifier_alias(name, target.name.as_str());
        }
    }

    /// The object identity an established pass-through factory forwards when its
    /// pass-through input is a local identifier (possibly through nested
    /// pass-through factories). Any other value is a fresh or unknown object.
    fn factory_identity_source(&self, expression: &Expression<'_>, depth: usize) -> Option<String> {
        if depth >= 8 {
            return None;
        }
        let Expression::CallExpression(call) = transparent_expression(expression) else {
            return None;
        };
        let name = expression_path_name(call.callee.get_inner_expression())?;
        let (_, parameter) = self
            .factory_spellings
            .iter()
            .find(|(spelling, _)| spelling == &name)?;
        let parameter = (*parameter)?;
        let argument = call
            .arguments
            .get(parameter)
            .and_then(|argument| argument.as_expression())?;
        match transparent_expression(argument) {
            Expression::Identifier(identifier) => Some(identifier.name.to_string()),
            nested @ Expression::CallExpression(_) => {
                self.factory_identity_source(nested, depth + 1)
            }
            // A freshly constructed inline input has no local name. The exact
            // output binding still needs to be known as a pass-through output
            // so a later write or escape can refuse that input shape
            // conservatively; one shared anonymous root never grants credit.
            _ => Some("<anonymous-factory-input>".to_string()),
        }
    }

    /// Record a simple binding or destructured projection that may be a
    /// non-mutating `Object`/`Reflect` intrinsic. The candidate is resolved
    /// only after namespace aliases reach their fixed point in `finish`.
    fn record_read_intrinsic_candidate(&mut self, local: &str, expression: &Expression<'_>) {
        let Some((object, Some(method))) = member_access_parts(transparent_expression(expression))
        else {
            return;
        };
        if !nonmutating_method_name(&method) {
            return;
        }
        if let Expression::Identifier(object) = transparent_expression(object) {
            self.potential_read_intrinsic_candidates.push((
                local.to_string(),
                object.name.to_string(),
                method,
            ));
        }
    }

    /// Mark the object identities in `expression` as escaped, except roots
    /// used only for a member read (`input.size` does not hand `input` to the
    /// container or callee receiving that property value).
    fn record_expression_escape(&mut self, expression: &Expression<'_>) {
        self.escaped_bindings
            .extend(expression_escape_reads(expression));
    }

    fn record_argument_escape(&mut self, argument: &Argument<'_>) {
        if let Argument::SpreadElement(spread) = argument {
            self.escaped_bindings
                .extend(expression_argument_escape_reads(&spread.argument));
        } else if let Some(expression) = argument.as_expression() {
            self.escaped_bindings
                .extend(expression_argument_escape_reads(expression));
        }
    }

    fn deferred_argument_reads(arguments: &[Argument<'_>]) -> Vec<String> {
        let mut reads = Vec::new();
        for argument in arguments {
            if let Argument::SpreadElement(spread) = argument {
                reads.extend(expression_argument_escape_reads(&spread.argument));
            } else if let Some(expression) = argument.as_expression() {
                reads.extend(expression_argument_escape_reads(expression));
            }
        }
        reads.sort();
        reads.dedup();
        reads
    }

    fn factory_pass_through_parameter(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
    ) -> Option<usize> {
        let name = expression_path_name(call.callee.get_inner_expression())?;
        let (_, parameter) = self
            .factory_spellings
            .iter()
            .find(|(spelling, _)| spelling == &name)?;
        *parameter
    }
}

impl<'a> Visit<'a> for BindingScan {
    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.dynamic_code |= dynamic_code_name(identifier.name.as_str());
        *self
            .bindings
            .entry(identifier.name.to_string())
            .or_insert(0) += 1;
    }

    fn visit_identifier_reference(&mut self, identifier: &oxc_ast::ast::IdentifierReference<'a>) {
        self.dynamic_code |= dynamic_code_name(identifier.name.as_str());
    }

    fn visit_identifier_name(&mut self, identifier: &oxc_ast::ast::IdentifierName<'a>) {
        self.dynamic_code |= dynamic_code_name(identifier.name.as_str());
    }

    fn visit_ts_type(&mut self, _type: &oxc_ast::ast::TSType<'a>) {}

    fn visit_with_statement(&mut self, statement: &oxc_ast::ast::WithStatement<'a>) {
        self.dynamic_code = true;
        walk::walk_with_statement(self, statement);
    }

    fn visit_import_declaration(&mut self, import: &oxc_ast::ast::ImportDeclaration<'a>) {
        if self.scan_imports {
            self.imports_uncertain |= import_makes_intrinsics_uncertain(
                &self.test_file,
                self.owner_file.as_deref(),
                import,
            );
        }
        walk::walk_import_declaration(self, import);
    }

    fn visit_expression_statement(&mut self, statement: &oxc_ast::ast::ExpressionStatement<'a>) {
        if let Expression::CallExpression(call) = transparent_expression(&statement.expression)
            && let Some((object, _)) = member_access_parts(call.callee.get_inner_expression())
        {
            self.directly_observed_receiver_spans.extend(
                member_object_identifier_uses(object)
                    .into_iter()
                    .map(|(_, span)| span),
            );
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_variable_declarator(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            if let Some(name) = super::owners::binding_identifier_name(&declarator.id) {
                self.record_binding_expression(name, init);
                self.record_read_intrinsic_candidate(name, init);
                if let Some(source) = self.factory_identity_source(init, 0) {
                    self.record_identity_alias(name, &source);
                    self.factory_output_bindings.insert(name.to_string());
                } else if !matches!(transparent_expression(init), Expression::Identifier(_)) {
                    self.record_expression_escape(init);
                }
            } else {
                for name in super::owners::binding_pattern_names(&declarator.id) {
                    self.record_binding_value(&name, init);
                }
                for name in opaque_destructured_binding_names(&declarator.id) {
                    self.destructured_bindings.insert(name);
                }
                let plain_object_read = matches!(
                    &declarator.id,
                    BindingPattern::ObjectPattern(pattern)
                        if object_pattern_is_plain_read(pattern)
                            && matches!(transparent_expression(init), Expression::Identifier(_))
                );
                if !plain_object_read {
                    self.record_expression_escape(init);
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
                let name = identifier.name.as_str();
                self.record_binding_expression(name, &assignment.right);
                self.record_read_intrinsic_candidate(name, &assignment.right);
                if let Some(source) = self.factory_identity_source(&assignment.right, 0) {
                    self.record_identity_alias(name, &source);
                    self.factory_output_bindings.insert(name.to_string());
                } else if !matches!(
                    transparent_expression(&assignment.right),
                    Expression::Identifier(_)
                ) {
                    self.record_expression_escape(&assignment.right);
                }
            } else {
                for name in super::owners::assignment_target_names(&assignment.left) {
                    self.destructured_bindings.insert(name.clone());
                    self.record_binding_value(&name, &assignment.right);
                }
                self.record_expression_escape(&assignment.right);
            }
            for root in super::owners::assignment_target_member_root_names(&assignment.left) {
                self.record_binding_value(&root, &assignment.right);
                self.record_expression_escape(&assignment.right);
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
            } else if let Some((object_reads, method)) = mutation_member_access(callee) {
                self.potential_namespace_intrinsic_mutations
                    .push((object_reads, method, root));
            }
        }

        if let Some((object, _)) = member_access_parts(callee) {
            self.member_receiver_uses
                .extend(member_object_identifier_uses(object));
            if let Some(source) = self.factory_identity_source(object, 0) {
                let span = object.span();
                self.member_receiver_uses
                    .push((source, (span.start, span.end)));
            }
        }
        let span = call.span();
        if is_expect_chain(callee) {
            self.assertion_spans.push((span.start, span.end));
        } else if let Some(pass_through) = self.factory_pass_through_parameter(call) {
            for (index, argument) in call.arguments.iter().enumerate() {
                if index != pass_through {
                    self.record_argument_escape(argument);
                }
            }
        } else {
            let deferred_callee = match transparent_expression(callee) {
                Expression::Identifier(identifier) => {
                    DeferredCallee::Binding(identifier.name.to_string())
                }
                expression => {
                    if let Some((object, method)) = member_access_parts(expression) {
                        let exact_object = match transparent_expression(object) {
                            Expression::Identifier(identifier) => Some(identifier.name.to_string()),
                            _ => None,
                        };
                        DeferredCallee::Member {
                            exact_object,
                            method,
                        }
                    } else {
                        DeferredCallee::Opaque
                    }
                }
            };
            let argument_reads = Self::deferred_argument_reads(&call.arguments);
            if !argument_reads.is_empty() {
                self.deferred_call_escapes.push(DeferredCallEscape {
                    callee: deferred_callee,
                    argument_reads,
                });
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &oxc_ast::ast::NewExpression<'a>) {
        for argument in &new.arguments {
            self.record_argument_escape(argument);
        }
        walk::walk_new_expression(self, new);
    }

    fn visit_tagged_template_expression(
        &mut self,
        tagged: &oxc_ast::ast::TaggedTemplateExpression<'a>,
    ) {
        for expression in &tagged.quasi.expressions {
            self.record_expression_escape(expression);
        }
        walk::walk_tagged_template_expression(self, tagged);
    }

    fn visit_return_statement(&mut self, statement: &oxc_ast::ast::ReturnStatement<'a>) {
        if let Some(argument) = &statement.argument {
            self.record_expression_escape(argument);
        }
        walk::walk_return_statement(self, statement);
    }

    fn visit_throw_statement(&mut self, statement: &oxc_ast::ast::ThrowStatement<'a>) {
        self.record_expression_escape(&statement.argument);
        walk::walk_throw_statement(self, statement);
    }

    fn visit_yield_expression(&mut self, expression: &oxc_ast::ast::YieldExpression<'a>) {
        if let Some(argument) = &expression.argument {
            self.record_expression_escape(argument);
        }
        walk::walk_yield_expression(self, expression);
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        if arrow.expression {
            for statement in &arrow.body.statements {
                if let Statement::ExpressionStatement(expression_statement) = statement {
                    self.record_expression_escape(&expression_statement.expression);
                }
            }
        }
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_static_member_expression(
        &mut self,
        member: &oxc_ast::ast::StaticMemberExpression<'a>,
    ) {
        self.member_receiver_uses
            .extend(member_object_identifier_uses(&member.object));
        self.dynamic_code |= member.property.name.as_str() == "constructor";
        if sensitive_member_projection_name(member.property.name.as_str())
            || member_projection_is_sensitive(&member.object)
        {
            self.escaped_bindings
                .extend(expression_identifier_reads(&member.object));
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(
        &mut self,
        member: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        self.dynamic_code |= computed_member_dynamic_code_access(member);
        self.member_receiver_uses
            .extend(member_object_identifier_uses(&member.object));
        if member
            .static_property_name()
            .map(|name| sensitive_member_projection_name(name.as_ref()))
            .unwrap_or(true)
            || member_projection_is_sensitive(&member.object)
        {
            self.escaped_bindings
                .extend(expression_identifier_reads(&member.object));
        }
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_private_field_expression(
        &mut self,
        member: &oxc_ast::ast::PrivateFieldExpression<'a>,
    ) {
        self.member_receiver_uses
            .extend(member_object_identifier_uses(&member.object));
        if member_projection_is_sensitive(&member.object) {
            self.escaped_bindings
                .extend(expression_identifier_reads(&member.object));
        }
        walk::walk_private_field_expression(self, member);
    }

    fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
        if unary.operator == oxc_ast::ast::UnaryOperator::Delete
            && let Some((object, key)) =
                member_access_parts(transparent_expression(&unary.argument))
        {
            let root = super::owners::member_root_name(object).map(str::to_string);
            self.deleted_member_projections.push((root, key));
        }
        walk::walk_unary_expression(self, unary);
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

/// Identifier uses in the object chain of a member access. The projection may
/// invoke an accessor that returns the receiver, so the surrounding position
/// decides whether this object use remains directly observed.
fn member_object_identifier_uses(expression: &Expression<'_>) -> Vec<(String, (u32, u32))> {
    match transparent_expression(expression) {
        Expression::Identifier(identifier) => {
            let span = identifier.span();
            vec![(identifier.name.to_string(), (span.start, span.end))]
        }
        Expression::StaticMemberExpression(member) => member_object_identifier_uses(&member.object),
        Expression::ComputedMemberExpression(member) => {
            member_object_identifier_uses(&member.object)
        }
        Expression::PrivateFieldExpression(member) => member_object_identifier_uses(&member.object),
        Expression::ChainExpression(chain) => match &chain.expression {
            oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                member_object_identifier_uses(&member.object)
            }
            oxc_ast::ast::ChainElement::ComputedMemberExpression(member) => {
                member_object_identifier_uses(&member.object)
            }
            oxc_ast::ast::ChainElement::PrivateFieldExpression(member) => {
                member_object_identifier_uses(&member.object)
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn sensitive_member_projection_name(name: &str) -> bool {
    matches!(name, "constructor" | "prototype" | "__proto__")
}

/// `true` when a member chain reaches constructor or prototype capability,
/// or when a dynamic computed key might do so. These projections are not
/// passive reads of the receiver: mutating their result can replace the
/// asserted member lookup on the originating instance.
pub(super) fn member_projection_is_sensitive(expression: &Expression<'_>) -> bool {
    match transparent_expression(expression) {
        Expression::StaticMemberExpression(member) => {
            sensitive_member_projection_name(member.property.name.as_str())
                || member_projection_is_sensitive(&member.object)
        }
        Expression::ComputedMemberExpression(member) => {
            member
                .static_property_name()
                .map(|name| sensitive_member_projection_name(name.as_ref()))
                .unwrap_or(true)
                || member_projection_is_sensitive(&member.object)
        }
        Expression::PrivateFieldExpression(member) => {
            member_projection_is_sensitive(&member.object)
        }
        Expression::ChainExpression(chain) => match &chain.expression {
            oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                sensitive_member_projection_name(member.property.name.as_str())
                    || member_projection_is_sensitive(&member.object)
            }
            oxc_ast::ast::ChainElement::ComputedMemberExpression(member) => {
                member
                    .static_property_name()
                    .map(|name| sensitive_member_projection_name(name.as_ref()))
                    .unwrap_or(true)
                    || member_projection_is_sensitive(&member.object)
            }
            oxc_ast::ast::ChainElement::PrivateFieldExpression(member) => {
                member_projection_is_sensitive(&member.object)
            }
            _ => false,
        },
        _ => false,
    }
}

/// Identifier reads whose value may be handed onward as object identity. A
/// root used only as the object of an ordinary member projection is excluded;
/// constructor/prototype projections and every other read are conservatively
/// treated as object flow.
fn expression_escape_reads(expression: &Expression<'_>) -> Vec<String> {
    expression_escape_reads_with_member_policy(expression, true)
}

/// Argument evaluation is different from storing a projection: once a member
/// projection is handed to an unknown callee or constructor, the callee may
/// use it as a carrier back to the receiver. No member-object root is excluded
/// in that position.
fn expression_argument_escape_reads(expression: &Expression<'_>) -> Vec<String> {
    expression_escape_reads_with_member_policy(expression, false)
}

fn expression_escape_reads_with_member_policy(
    expression: &Expression<'_>,
    exclude_member_objects: bool,
) -> Vec<String> {
    #[derive(Default)]
    struct Visitor {
        reads: Vec<(String, (u32, u32))>,
        member_object_spans: HashSet<(u32, u32)>,
        exclude_member_objects: bool,
        sensitive_member_context: bool,
    }

    impl Visitor {
        fn exclude_member_object(&mut self, object: &Expression<'_>) {
            self.member_object_spans.extend(
                member_object_identifier_uses(object)
                    .into_iter()
                    .map(|(_, span)| span),
            );
        }
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_identifier_reference(
            &mut self,
            identifier: &oxc_ast::ast::IdentifierReference<'a>,
        ) {
            let span = identifier.span();
            self.reads
                .push((identifier.name.to_string(), (span.start, span.end)));
        }

        fn visit_function(
            &mut self,
            _function: &oxc_ast::ast::Function<'a>,
            _flags: oxc_syntax::scope::ScopeFlags,
        ) {
            // A closure body is not object flow at the point the closure value
            // is built or passed. The program scan walks that body separately,
            // so a call inside it still contributes its own escape facts.
        }

        fn visit_arrow_function_expression(
            &mut self,
            _arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
        ) {
            // Same boundary as a function expression: captures are not the
            // object escaping into the receiver of the closure value itself.
        }

        fn visit_static_member_expression(
            &mut self,
            member: &oxc_ast::ast::StaticMemberExpression<'a>,
        ) {
            let sensitive = sensitive_member_projection_name(member.property.name.as_str())
                || member_projection_is_sensitive(&member.object);
            let outer_sensitive = self.sensitive_member_context;
            self.sensitive_member_context |= sensitive;
            if self.exclude_member_objects && !self.sensitive_member_context {
                self.exclude_member_object(&member.object);
            }
            walk::walk_static_member_expression(self, member);
            self.sensitive_member_context = outer_sensitive;
        }

        fn visit_computed_member_expression(
            &mut self,
            member: &oxc_ast::ast::ComputedMemberExpression<'a>,
        ) {
            let sensitive = member
                .static_property_name()
                .map(|name| sensitive_member_projection_name(name.as_ref()))
                .unwrap_or(true)
                || member_projection_is_sensitive(&member.object);
            let outer_sensitive = self.sensitive_member_context;
            self.sensitive_member_context |= sensitive;
            if self.exclude_member_objects && !self.sensitive_member_context {
                self.exclude_member_object(&member.object);
            }
            walk::walk_computed_member_expression(self, member);
            self.sensitive_member_context = outer_sensitive;
        }

        fn visit_private_field_expression(
            &mut self,
            member: &oxc_ast::ast::PrivateFieldExpression<'a>,
        ) {
            let sensitive = member_projection_is_sensitive(&member.object);
            let outer_sensitive = self.sensitive_member_context;
            self.sensitive_member_context |= sensitive;
            if self.exclude_member_objects && !self.sensitive_member_context {
                self.exclude_member_object(&member.object);
            }
            walk::walk_private_field_expression(self, member);
            self.sensitive_member_context = outer_sensitive;
        }
    }

    let mut visitor = Visitor {
        exclude_member_objects,
        ..Visitor::default()
    };
    visitor.visit_expression(expression);
    let mut reads: Vec<String> = visitor
        .reads
        .into_iter()
        .filter(|(_, span)| !visitor.member_object_spans.contains(span))
        .map(|(name, _)| name)
        .collect();
    reads.sort();
    reads.dedup();
    reads
}

/// `true` for a test assertion chain rooted at `expect`. Method receivers
/// inside that chain are observations for the oracle; calls nested in its
/// arguments are still scanned on their own.
fn is_expect_chain(expression: &Expression<'_>) -> bool {
    match transparent_expression(expression) {
        Expression::Identifier(identifier) => identifier.name == "expect",
        Expression::StaticMemberExpression(member) => is_expect_chain(&member.object),
        Expression::ComputedMemberExpression(member) => is_expect_chain(&member.object),
        Expression::CallExpression(call) => is_expect_chain(&call.callee),
        Expression::ChainExpression(chain) => match &chain.expression {
            oxc_ast::ast::ChainElement::CallExpression(call) => is_expect_chain(&call.callee),
            oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                is_expect_chain(&member.object)
            }
            oxc_ast::ast::ChainElement::ComputedMemberExpression(member) => {
                is_expect_chain(&member.object)
            }
            _ => false,
        },
        _ => false,
    }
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

/// Intrinsics established not to install or replace an instance member. The
/// freezing/sealing entries alter extensibility only; they are retained so a
/// deliberately frozen exact instance keeps the positive control.
fn nonmutating_method_name(name: &str) -> bool {
    matches!(
        name,
        "freeze"
            | "seal"
            | "preventExtensions"
            | "keys"
            | "hasOwn"
            | "getOwnPropertyNames"
            | "getOwnPropertySymbols"
            | "getOwnPropertyDescriptor"
            | "getOwnPropertyDescriptors"
            | "is"
            | "isExtensible"
            | "isFrozen"
            | "isSealed"
            | "ownKeys"
    )
}

/// Namespace roots established as exact whole-object aliases. This positive
/// answer is deliberately much narrower than the mutation scan's may-be set:
/// merely reading or carrying a namespace member does not make a local object
/// the namespace itself.
fn propagate_exact_aliases(
    exact: &mut HashSet<String>,
    bindings: &HashMap<String, usize>,
    writes: &HashSet<String>,
    identity_aliases: &HashMap<String, HashSet<String>>,
) {
    let singular_unwritten =
        |name: &str| bindings.get(name).copied() == Some(1) && !writes.contains(name);
    loop {
        let mut changed = false;
        for (left, rights) in identity_aliases {
            let left_exact = exact.contains(left);
            let right_exact = rights.iter().any(|right| exact.contains(right));
            if left_exact || right_exact {
                if !left_exact && singular_unwritten(left) {
                    changed |= exact.insert(left.clone());
                }
                for right in rights {
                    if !exact.contains(right) && singular_unwritten(right) {
                        changed |= exact.insert(right.clone());
                    }
                }
            }
        }
        if !changed {
            return;
        }
    }
}

fn exact_intrinsic_namespaces(
    bindings: &HashMap<String, usize>,
    writes: &HashSet<String>,
    identity_aliases: &HashMap<String, HashSet<String>>,
) -> HashSet<String> {
    let mut exact: HashSet<String> = ["Object", "Reflect", "globalThis"]
        .into_iter()
        .filter(|root| !bindings.contains_key(*root))
        .map(str::to_string)
        .collect();
    propagate_exact_aliases(&mut exact, bindings, writes, identity_aliases);
    exact
}

/// Grow an intrinsic-capability seed set through exact object-identity
/// aliases. The alias map is symmetric, but walking directed edges keeps this
/// linear in the number of alias facts at each fixed-point step.
fn propagate_capability_aliases(
    bindings: &mut HashSet<String>,
    identity_aliases: &HashMap<String, HashSet<String>>,
) {
    loop {
        let newly_resolved: Vec<String> = identity_aliases
            .iter()
            .filter(|(name, targets)| {
                !bindings.contains(*name) && targets.iter().any(|target| bindings.contains(target))
            })
            .map(|(name, _)| name.clone())
            .collect();
        if newly_resolved.is_empty() {
            break;
        }
        bindings.extend(newly_resolved);
    }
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

/// `true` when a pass-through input expression can itself construct or yield
/// an instance rather than naming a local input binding. Those expressions
/// need the conservative factory-output check above because mutations of the
/// output binding cannot be tied back to a named input object.
fn object_constructing_expression(expression: &Expression<'_>) -> bool {
    match transparent_expression(expression) {
        Expression::NewExpression(_) | Expression::CallExpression(_) => true,
        Expression::LogicalExpression(logical) => {
            object_constructing_expression(&logical.left)
                || object_constructing_expression(&logical.right)
        }
        Expression::ConditionalExpression(conditional) => {
            object_constructing_expression(&conditional.consequent)
                || object_constructing_expression(&conditional.alternate)
        }
        Expression::SequenceExpression(sequence) => sequence
            .expressions
            .last()
            .is_some_and(object_constructing_expression),
        Expression::AssignmentExpression(assignment) => {
            object_constructing_expression(&assignment.right)
        }
        _ => false,
    }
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
    if context.environment.binding_escapes(name)
        || context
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
