//! Input safety for a pass-through instance factory (#21066).
//!
//! A pass-through factory can return the very object the test passed. The
//! input is safe when it cannot satisfy the owner's `instanceof` guard (a
//! primitive or an ordinary object/array literal), or when it is exactly an
//! instance established to inherit the changed member. Everything else is
//! judged from the node, never from a lexical prefix. A small immutable-value
//! environment covers the usual test shapes: direct constants, loops over a
//! literal array, and `forEach` callbacks. Unresolved inputs stay creditable
//! only when the test file has no visible way to make an overriding object.

use super::parse::parse_on_worker;
use super::{
    TypeScriptOwner, TypeScriptTest, bounded_read, read_source_text, source_type_for,
    ts_mask_literals_and_comments,
};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpression, BindingPattern, Expression, ForStatementLeft, Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// How an input expression relates to the factory's pass-through guard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputSafety {
    /// Either the guard rejects it, or the passed instance is established not
    /// to override the owner's member.
    Safe,
    /// The value is unresolved. The file-capability rule decides it.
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

/// Immutable input facts visible in one test file, plus the object writes
/// that can make a resolved constant override the owner's member.
#[derive(Clone, Debug, Default)]
struct InputEnvironment {
    initializers: HashMap<String, InputInitializer>,
    mutation_intrinsics: bool,
    member_writes: HashMap<String, HashSet<Option<String>>>,
    intrinsic_mutations: HashSet<String>,
}

impl InputEnvironment {
    fn writes_can_override(writes: &HashSet<Option<String>>, member_name: &str) -> bool {
        writes.iter().any(|write| {
            write
                .as_deref()
                .is_none_or(|name| name == member_name || name == "__proto__")
        })
    }

    fn binding_mutation_can_override(&self, name: &str, member_name: &str) -> bool {
        self.intrinsic_mutations.contains(name)
            || self
                .member_writes
                .get(name)
                .is_some_and(|writes| Self::writes_can_override(writes, member_name))
    }

    fn mutation_can_override(&self, member_name: &str) -> bool {
        !self.intrinsic_mutations.is_empty()
            || self
                .member_writes
                .values()
                .any(|writes| Self::writes_can_override(writes, member_name))
    }
}

struct CachedEnvironment {
    root: Option<PathBuf>,
    file: PathBuf,
    file_source: Option<String>,
    body: String,
    environment: Rc<InputEnvironment>,
}

thread_local! {
    static ENVIRONMENTS: std::cell::RefCell<HashMap<u64, CachedEnvironment>> =
        std::cell::RefCell::new(HashMap::new());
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
    constructor_names: &[String],
    factories: &[(String, Option<usize>)],
    argument: &str,
) -> bool {
    let environment = input_environment(test, workspace_root);
    let can_override =
        file_can_make_overriding_object(test, owner, constructor_names, factories, &environment);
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
    match expression_safety(&expression, context, 0) {
        InputSafety::Safe => true,
        InputSafety::Unknown => !can_override,
        InputSafety::Unsafe => false,
    }
}

fn input_environment(test: &TypeScriptTest, workspace_root: Option<&Path>) -> Rc<InputEnvironment> {
    let file_source = workspace_root
        .and_then(|root| {
            crate::analysis::committed_source::read_source_bytes(root, &test.file)
                .ok()
                .flatten()
        })
        .and_then(super::decode_source_bytes)
        .map(bounded_read::normalize_crlf)
        .or_else(|| read_source_text(&test.file));
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (workspace_root, &test.file, &file_source, &test.body_text).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(environment) = ENVIRONMENTS.with(|cache| {
        let cache = cache.borrow();
        let cached = cache.get(&key)?;
        (cached.root.as_deref() == workspace_root
            && cached.file == test.file
            && cached.file_source == file_source
            && cached.body == test.body_text)
            .then(|| cached.environment.clone())
    }) {
        return environment;
    }
    let mut environment = file_source
        .as_deref()
        .and_then(|source| scan_file_environment(&test.file, source))
        .unwrap_or_default();
    if let Some(body) = scan_body_environment(&test.file, &test.body_text) {
        merge_environment(&mut environment, body);
    } else {
        // A body that does not parse cannot establish any input facts. Keep
        // only the file-level facts and let unknown inputs use the capability
        // rule; this can only withhold credit through resolution failure.
    }
    let environment = Rc::new(environment);
    if test.body_text.len() <= 256 * 1024 {
        ENVIRONMENTS.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= 16 {
                cache.clear();
            }
            cache.insert(
                key,
                CachedEnvironment {
                    root: workspace_root.map(Path::to_path_buf),
                    file: test.file.clone(),
                    file_source,
                    body: test.body_text.clone(),
                    environment: environment.clone(),
                },
            );
        });
    }
    environment
}

fn merge_environment(into: &mut InputEnvironment, from: InputEnvironment) {
    // A test-body binding shadows a file-level binding of the same name.
    into.initializers.extend(from.initializers);
    into.mutation_intrinsics |= from.mutation_intrinsics;
    for (name, writes) in from.member_writes {
        into.member_writes.entry(name).or_default().extend(writes);
    }
    into.intrinsic_mutations.extend(from.intrinsic_mutations);
}

fn scan_file_environment(file: &Path, source: &str) -> Option<InputEnvironment> {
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
        Some(scan.finish(source_owned, candidates))
    })
    .ok()
    .flatten()
}

fn scan_body_environment(file: &Path, source: &str) -> Option<InputEnvironment> {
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
        Some(scan.finish(source_owned, candidates))
    })
    .ok()
    .flatten()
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

#[derive(Default)]
struct BindingScan {
    bindings: HashMap<String, usize>,
    writes: HashSet<String>,
    member_writes: HashMap<String, HashSet<Option<String>>>,
    intrinsic_mutations: HashSet<String>,
}

impl BindingScan {
    fn finish(self, source: String, candidates: Vec<Candidate>) -> InputEnvironment {
        let mutation_intrinsics = mutation_intrinsics_in(&source);
        let mut initializers = HashMap::new();
        for candidate in candidates {
            if self.bindings.get(&candidate.name).copied() == Some(1)
                && !self.writes.contains(&candidate.name)
            {
                initializers.insert(candidate.name, candidate.initializer);
            }
        }
        InputEnvironment {
            initializers,
            mutation_intrinsics,
            member_writes: self.member_writes,
            intrinsic_mutations: self.intrinsic_mutations,
        }
    }
}

impl BindingScan {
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
}

impl<'a> Visit<'a> for BindingScan {
    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        *self
            .bindings
            .entry(identifier.name.to_string())
            .or_insert(0) += 1;
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        let callee = call.callee.get_inner_expression();
        if [
            ("Object", "assign"),
            ("Object", "defineProperty"),
            ("Object", "defineProperties"),
            ("Object", "setPrototypeOf"),
            ("Reflect", "set"),
            ("Reflect", "defineProperty"),
            ("Reflect", "setPrototypeOf"),
        ]
        .iter()
        .any(|(object, method)| callee.is_specific_member_access(object, method))
            && let Some(target) = call
                .arguments
                .first()
                .and_then(|argument| argument.as_expression())
            && let Some(root) = super::owners::member_root_name(target)
        {
            self.intrinsic_mutations.insert(root.to_string());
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

fn mutation_intrinsics_in(source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    [
        "Object.create",
        "Object.assign",
        "Object.defineProperty",
        "Object.defineProperties",
        "Object.setPrototypeOf",
        "Reflect.set",
        "Reflect.defineProperty",
        "Reflect.setPrototypeOf",
        "__proto__",
    ]
    .iter()
    .any(|intrinsic| masked.contains(intrinsic))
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
    let Some(initializer) = context.environment.initializers.get(name) else {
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

/// `true` when the test file shows a way to make an overriding object: an
/// owner subclass spelling, a reflective/prototype mutation intrinsic, or an
/// imported class-like binding the subclass proof did not establish as safe.
fn file_can_make_overriding_object(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    constructor_names: &[String],
    factories: &[(String, Option<usize>)],
    environment: &InputEnvironment,
) -> bool {
    if environment.mutation_intrinsics || environment.mutation_can_override(owner.name.as_str()) {
        return true;
    }
    if test.scope_bindings.iter().any(|binding| {
        binding
            .class_heritage
            .as_ref()
            .is_some_and(|fact| class_chain_reaches_owner(test, constructor_names, &fact.name, 4))
    }) {
        return true;
    }
    let masked = ts_mask_literals_and_comments(&test.body_text);
    if constructor_names.iter().any(|constructor| {
        text_extends_constructor(&masked, constructor)
            || constructor.rsplit('.').next().is_some_and(|short| {
                short != constructor && text_extends_constructor(&masked, short)
            })
    }) {
        return true;
    }
    test.imports_in_file.iter().any(|import| {
        import.local.chars().next().is_some_and(char::is_uppercase)
            && !constructor_names.iter().any(|name| name == &import.local)
            && !factories
                .iter()
                .any(|(spelling, _)| spelling == &import.local)
            && !test
                .type_only_import_locals
                .iter()
                .any(|name| name == &import.local)
    })
}

fn class_chain_reaches_owner(
    test: &TypeScriptTest,
    constructor_names: &[String],
    class_name: &str,
    depth: usize,
) -> bool {
    if depth == 0 {
        return false;
    }
    let Some(fact) = test
        .scope_bindings
        .iter()
        .find(|binding| binding.name == class_name)
        .and_then(|binding| binding.class_heritage.as_ref())
    else {
        return false;
    };
    constructor_names.iter().any(|name| name == &fact.base)
        || class_chain_reaches_owner(test, constructor_names, &fact.base, depth - 1)
}

fn text_extends_constructor(masked: &str, constructor: &str) -> bool {
    if constructor.is_empty() || !constructor.chars().all(is_safe_javascript_identifier_char) {
        return false;
    }
    masked.match_indices("extends").any(|(at, word)| {
        let before_ok = masked[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_safe_javascript_identifier_char(ch));
        let rest = masked[at + word.len()..].trim_start();
        before_ok
            && rest.strip_prefix(constructor).is_some_and(|after| {
                after
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_safe_javascript_identifier_char(ch))
            })
    })
}

fn is_safe_javascript_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}
