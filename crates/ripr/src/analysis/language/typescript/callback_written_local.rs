//! A test-local record of callback runs cannot witness an edit to an
//! unrelated side effect (#20895, follow-up to #18059).
//!
//! `const order: string[] = []; h.hook('a', () => { order.push('first') });
//! h.run(); expect(order).toEqual([..])` reads whether, in what order and how
//! often the callbacks ran. An edit to `this.names.push('x')`, a
//! `console.debug(..)` or a `Object.defineProperty(fn, 'name', ..)` inside
//! `hook` decides none of that.
//!
//! This reader only answers for the #18059 reading in
//! [`super::classifier`], and only WITHDRAWS credit. Both halves must be
//! shown; anything outside the two allow-lists keeps the earlier reading:
//!
//! - the test body is straight line code: literal locals, instances or calls
//!   of the owner module, inline callbacks that only write literals to those
//!   locals, and assertions of a local against literals;
//! - the old and the new changed statement are each one of: a statement
//!   `push` onto a private array the owner file never reads, a `console`
//!   message, or a `defineProperty` of a debug name nothing reads, with
//!   arguments that cannot throw; only one line of the statement changed and
//!   nothing after it can leave the function early.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    AccessorProperty, Argument, ArrowFunctionExpression, AssignmentExpression,
    AssignmentTargetPropertyIdentifier, AssignmentTargetPropertyProperty, BindingPattern,
    BindingProperty, CallExpression, Class, ComputedMemberExpression, Decorator, Expression,
    ExpressionStatement, ForInStatement, FormalParameters, Function, IdentifierReference,
    ImportDeclaration, ImportDeclarationSpecifier, ImportExpression, MethodDefinition,
    NewExpression, ObjectAssignmentTarget, ObjectExpression, ObjectPattern, ObjectPropertyKind,
    PropertyDefinition, PropertyKind, SimpleAssignmentTarget, Statement, StaticMemberExpression,
    TSImportEqualsDeclaration, TSType, TSTypeName, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::operator::BinaryOperator;
use oxc_syntax::scope::ScopeFlags;

use super::parse::parse_on_worker;
use super::related_tests::{import_source_matches_owner, run_cached_inert_change};
use super::source_type_for;
use super::tsconfig::TsAliasMap;
use super::types::{TypeScriptOwner, TypeScriptTest};

const RUNNER_MODULES: &[&str] = &[
    "vitest",
    "@jest/globals",
    "node:test",
    "bun:test",
    "chai",
    "assert",
    "assert/strict",
    "node:assert",
    "node:assert/strict",
];

/// Property names whose redefinition only renames a function; `then`, `call`
/// or `toString` would change how it is run or read.
const DEBUG_NAME_KEYS: &[&str] = &["name", "displayName", ""];

const CONSOLE_WRITERS: &[&str] = &["log", "info", "debug", "warn", "error"];

/// What the owner-file half depends on, so one run reads and parses the file
/// once per changed statement however many tests are asked about it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct OwnerChange {
    path: PathBuf,
    owner_lines: (usize, usize),
    line: String,
    old_line: String,
    changed_lines: Vec<usize>,
}

/// `true` when `observed` reads a test local declared from a literal and
/// written only by the test's own callbacks, and the changed statement cannot
/// decide whether, in what order or with what arguments those callbacks run.
/// `changed_lines` holds the new-side position of every added and removed line
/// of the owner file.
#[allow(
    clippy::too_many_arguments,
    reason = "structurally distinct finding inputs; bundling them would allocate"
)]
pub(super) fn change_cannot_reach_callback_record(
    observed: &str,
    line_text: &str,
    old_line_text: Option<&str>,
    changed_lines: &[usize],
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let observed = observed.trim();
    let root = observed.strip_suffix(".length").unwrap_or(observed);
    if root.is_empty() || !root.chars().all(word_char) {
        return false;
    }
    let (Some(old_line), Some(workspace)) = (old_line_text, workspace_root) else {
        return false;
    };
    let body = test.body_text.as_str();
    // The body must write the asserted local somewhere.
    let writes = [".push(", ".unshift(", "++", "--", " +=", " ="]
        .iter()
        .any(|write| body.contains(&format!("{root}{write}")))
        || ["++", "--"]
            .iter()
            .any(|write| body.contains(&format!("{write}{root}")));
    if !writes || !test.mocks_in_file.is_empty() {
        return false;
    }
    let change = OwnerChange {
        path: workspace.join(&owner.file),
        owner_lines: (owner.start_line, owner.end_line),
        line: line_text.trim().to_string(),
        old_line: old_line.trim().to_string(),
        changed_lines: changed_lines.to_vec(),
    };
    if !run_cached_inert_change(&change, || owner_change_is_inert(&change)) {
        return false;
    }
    // Every name the test imports comes from the runner or the owner module.
    let mut owner_imports = Vec::new();
    for import in test.imports_in_file.iter() {
        if RUNNER_MODULES.contains(&import.source.as_str()) {
            continue;
        }
        if import.namespace
            || !import_source_matches_owner(import, &test.file, owner, alias_map, Some(workspace))
        {
            return false;
        }
        owner_imports.push(import.local.clone());
    }
    // Classes the whole test file only constructs and calls: nothing in it
    // patches their prototype (read once per file at extraction).
    let classes: Vec<String> = test.stable_static_class_imports.to_vec();
    let test_type = source_type_for(&test.file);
    let root = root.to_string();
    let body = body.to_string();
    parse_on_worker(&test.file, &body, move |_, body, allocator| {
        test_only_records_callbacks(body, test_type, &root, &owner_imports, &classes, allocator)
    })
    .unwrap_or(false)
}

fn owner_change_is_inert(change: &OwnerChange) -> bool {
    let Some(source) =
        super::read_source_text(&change.path).map(super::bounded_read::normalize_crlf)
    else {
        return false;
    };
    if ![".push", "console.", "defineProperty"]
        .iter()
        .any(|form| source.contains(form))
    {
        return false;
    }
    let change = change.clone();
    parse_on_worker(
        &change.path.clone(),
        &source,
        move |file, source, allocator| {
            change_is_inert(&change, source, source_type_for(file), allocator)
        },
    )
    .unwrap_or(false)
}

// ---------------------------------------------------------------- test side

fn literal(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::UnaryExpression(unary) => {
            unary.operator.as_str() == "-" && literal(&unary.argument)
        }
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .all(|element| element.as_expression().is_some_and(literal)),
        Expression::ObjectExpression(object) => {
            object.properties.iter().all(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    property.kind == PropertyKind::Init
                        && !property.computed
                        && !property.shorthand
                        && !property.method
                        && literal(&property.value)
                }
                ObjectPropertyKind::SpreadProperty(_) => false,
            })
        }
        _ => false,
    }
}

struct TestNames<'r> {
    root: &'r str,
    imports: &'r [String],
    classes: &'r [String],
    records: Vec<String>,
    instances: Vec<String>,
    root_written: bool,
}

fn test_only_records_callbacks(
    body: &str,
    source_type: SourceType,
    root: &str,
    imports: &[String],
    classes: &[String],
    allocator: &Allocator,
) -> bool {
    let parsed = oxc_parser::Parser::new(allocator, body, source_type).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return false;
    }
    let [Statement::ExpressionStatement(registration)] = parsed.program.body.as_slice() else {
        return false;
    };
    let Expression::CallExpression(registration) = &registration.expression else {
        return false;
    };
    let statements = registration.arguments.iter().find_map(|argument| {
        let (params, body) = match argument {
            Argument::ArrowFunctionExpression(arrow) if !arrow.expression => {
                (&arrow.params, &arrow.body)
            }
            Argument::FunctionExpression(function) => (&function.params, function.body.as_ref()?),
            _ => return None,
        };
        (params.items.is_empty() && params.rest.is_none()).then_some(&body.statements)
    });
    let Some(statements) = statements else {
        return false;
    };
    let mut names = TestNames {
        root,
        imports,
        classes,
        records: Vec::new(),
        instances: Vec::new(),
        root_written: false,
    };
    statements
        .iter()
        .all(|statement| names.statement(statement))
        && names.root_written
}

impl TestNames<'_> {
    fn statement(&mut self, statement: &Statement<'_>) -> bool {
        match statement {
            Statement::VariableDeclaration(declaration) => {
                declaration.declarations.iter().all(|declarator| {
                    let (BindingPattern::BindingIdentifier(id), Some(init)) =
                        (&declarator.id, &declarator.init)
                    else {
                        return false;
                    };
                    let name = id.name.to_string();
                    if self.imports.contains(&name)
                        || self.records.contains(&name)
                        || self.instances.contains(&name)
                    {
                        return false;
                    }
                    if literal(init) {
                        self.records.push(name);
                        return true;
                    }
                    let built = match init {
                        Expression::NewExpression(built) => {
                            self.imported(&built.callee)
                                && matches!(&built.callee, Expression::Identifier(id)
                                    if self.classes.iter().any(|name| name == id.name.as_str()))
                                && built
                                    .arguments
                                    .iter()
                                    .all(|argument| self.argument(argument))
                        }
                        Expression::CallExpression(call) => {
                            self.imported(&call.callee)
                                && call
                                    .arguments
                                    .iter()
                                    .all(|argument| self.argument(argument))
                        }
                        _ => false,
                    };
                    self.instances.push(name);
                    built
                })
            }
            Statement::ExpressionStatement(statement) => {
                let expression = match &statement.expression {
                    Expression::AwaitExpression(awaited) => &awaited.argument,
                    other => other,
                };
                let Expression::CallExpression(call) = expression else {
                    return false;
                };
                self.assertion(call) || self.owner_call(call)
            }
            Statement::EmptyStatement(_) => true,
            _ => false,
        }
    }

    fn imported(&self, callee: &Expression<'_>) -> bool {
        matches!(callee, Expression::Identifier(id)
            if self.imports.iter().any(|name| name == id.name.as_str()))
    }

    /// `owner(..)` or `instance.method(..)`, handed literals and callbacks.
    fn owner_call(&mut self, call: &CallExpression<'_>) -> bool {
        let callee_ok = self.imported(&call.callee)
            || matches!(&call.callee, Expression::StaticMemberExpression(member)
                if !matches!(member.property.name.as_str(), "call" | "apply" | "bind")
                    && matches!(&member.object, Expression::Identifier(object)
                        if self.instances.iter().any(|name| name == object.name.as_str())));
        callee_ok
            && call
                .arguments
                .iter()
                .all(|argument| self.argument(argument))
    }

    fn argument(&mut self, argument: &Argument<'_>) -> bool {
        match argument {
            Argument::ArrowFunctionExpression(arrow) => {
                if arrow.expression {
                    matches!(arrow.body.statements.as_slice(),
                        [Statement::ExpressionStatement(only)] if self.write(&only.expression))
                } else {
                    self.callback_body(&arrow.body.statements)
                }
            }
            Argument::FunctionExpression(function) => function
                .body
                .as_ref()
                .is_some_and(|body| self.callback_body(&body.statements)),
            other => other.as_expression().is_some_and(literal),
        }
    }

    fn callback_body(&mut self, statements: &[Statement<'_>]) -> bool {
        statements.iter().all(|statement| {
            matches!(statement, Statement::ExpressionStatement(only)
                if self.write(&only.expression))
        })
    }

    /// `record.push(literal)`, `record++`, `record += literal`.
    fn write(&mut self, expression: &Expression<'_>) -> bool {
        let written = match expression {
            Expression::CallExpression(call) => match &call.callee {
                Expression::StaticMemberExpression(member)
                    if matches!(member.property.name.as_str(), "push" | "unshift")
                        && call
                            .arguments
                            .iter()
                            .all(|argument| argument.as_expression().is_some_and(literal)) =>
                {
                    match &member.object {
                        Expression::Identifier(object) => Some(object.name.as_str()),
                        _ => None,
                    }
                }
                _ => None,
            },
            Expression::UpdateExpression(update) => match &update.argument {
                SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => Some(id.name.as_str()),
                _ => None,
            },
            Expression::AssignmentExpression(assignment) if literal(&assignment.right) => {
                assignment
                    .left
                    .as_simple_assignment_target()
                    .and_then(|target| match target {
                        SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                            Some(id.name.as_str())
                        }
                        _ => None,
                    })
            }
            _ => None,
        };
        let Some(written) = written else {
            return false;
        };
        self.root_written |= written == self.root;
        self.records.iter().any(|name| name == written)
    }

    /// `expect(record).toX(literal)` or `assert.x(record, literal)`.
    fn assertion(&self, call: &CallExpression<'_>) -> bool {
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return false;
        };
        let read = |expression: &Expression<'_>| {
            let object = match expression {
                Expression::StaticMemberExpression(member) if member.property.name == "length" => {
                    &member.object
                }
                other => other,
            };
            matches!(object, Expression::Identifier(id)
                if self.records.iter().any(|name| name == id.name.as_str()))
        };
        let literals = |arguments: &[Argument<'_>]| {
            arguments
                .iter()
                .all(|argument| argument.as_expression().is_some_and(literal))
        };
        let mut object = &member.object;
        if let Expression::StaticMemberExpression(inner) = object
            && inner.property.name == "not"
        {
            object = &inner.object;
        }
        match object {
            Expression::CallExpression(expect) => {
                matches!(&expect.callee, Expression::Identifier(id) if id.name == "expect")
                    && matches!(expect.arguments.as_slice(),
                        [actual] if actual.as_expression().is_some_and(read))
                    && literals(&call.arguments)
            }
            Expression::Identifier(id) if id.name == "assert" => {
                matches!(call.arguments.as_slice(), [actual, rest @ ..]
                    if actual.as_expression().is_some_and(read) && literals(rest))
            }
            _ => false,
        }
    }
}

// --------------------------------------------------------------- owner side

/// The function around the changed statement.
#[derive(Clone)]
struct Enclosing {
    statements: Vec<Span>,
    last_is_return: bool,
    body: Span,
    expression_body: bool,
}

#[derive(Clone)]
struct Parameter {
    name: String,
    /// Annotated `string`, `number` or `boolean`.
    primitive: bool,
    /// Annotated with a function type.
    function: bool,
}

/// One walk of a module: the statement at `target` and every construct that
/// can read a property or an element without naming it.
struct Finder {
    target: u32,
    stack: Vec<Enclosing>,
    scopes: Vec<Vec<Parameter>>,
    params: Vec<Parameter>,
    found: Option<(Span, Enclosing)>,
    /// Property names read, written or destructured.
    members: HashSet<String>,
    /// A computed key, a whole-object read, a spread or a `for..in`.
    dynamic: bool,
    /// Offsets of the array name in `name.push(..);` / `this.name.push(..);`.
    statement_pushes: HashSet<usize>,
    classes: HashSet<String>,
    constructed: HashSet<String>,
    /// Identifiers called as functions, with the call's offset.
    called: Vec<(String, u32)>,
    declared: HashSet<String>,
    /// Runtime bindings another module supplies (`import`, `require`).
    foreign: HashSet<String>,
    references: Vec<(String, u32)>,
    /// Offsets of identifiers that are the callee of a direct `f(..)`.
    callees: HashSet<u32>,
    /// Each declarator's bound names and initializer.
    initializers: Vec<(Vec<String>, Span)>,
    /// Values kept on an object: field initializers, `a.b = ..`.
    stored: Vec<Span>,
    /// Decorators, computed class members or `import(..)`: members of a
    /// class that the source does not spell.
    reshaped: bool,
}

impl Finder {
    fn new(target: u32) -> Self {
        Finder {
            target,
            stack: Vec::new(),
            scopes: Vec::new(),
            params: Vec::new(),
            found: None,
            members: HashSet::new(),
            dynamic: false,
            statement_pushes: HashSet::new(),
            classes: HashSet::new(),
            constructed: HashSet::new(),
            called: Vec::new(),
            declared: HashSet::new(),
            foreign: HashSet::from(["require".to_string()]),
            references: Vec::new(),
            callees: HashSet::new(),
            initializers: Vec::new(),
            stored: Vec::new(),
            reshaped: false,
        }
    }

    /// `true` when every value another module supplies is only ever called
    /// directly, never kept, handed on or made a method, so none of them can
    /// run with an instance as `this`.
    fn foreign_values_are_only_called(&self) -> bool {
        let mut foreign: HashSet<&str> = self.foreign.iter().map(String::as_str).collect();
        // A local built from such a call may hold a function too.
        loop {
            let before = foreign.len();
            for (bound, init) in &self.initializers {
                let tainted = self.references.iter().any(|(name, at)| {
                    init.start <= *at && *at < init.end && foreign.contains(name.as_str())
                });
                if tainted {
                    foreign.extend(bound.iter().map(String::as_str));
                }
            }
            if foreign.len() == before {
                break;
            }
        }
        self.references
            .iter()
            .filter(|(name, _)| foreign.contains(name.as_str()))
            .all(|(_, at)| {
                self.callees.contains(at)
                    && !self
                        .stored
                        .iter()
                        .any(|value| value.start <= *at && *at < value.end)
            })
    }

    /// `true` when the class instances may gain members the file does not
    /// spell out.
    fn instances_may_be_reshaped(&self) -> bool {
        self.reshaped
            || ["prototype", "__proto__", "setPrototypeOf"]
                .iter()
                .any(|name| self.members.contains(*name))
            || !self.foreign_values_are_only_called()
    }

    fn reads_a_debug_name(&self) -> bool {
        DEBUG_NAME_KEYS
            .iter()
            .any(|key| self.members.contains(*key))
    }

    fn enter(
        &mut self,
        params: &FormalParameters<'_>,
        statements: &[Statement<'_>],
        body: Span,
        expression_body: bool,
    ) {
        self.stack.push(Enclosing {
            statements: statements.iter().map(GetSpan::span).collect(),
            last_is_return: matches!(statements.last(), Some(Statement::ReturnStatement(_))),
            body,
            expression_body,
        });
        self.scopes.push(parameters(params));
    }

    fn leave(&mut self) {
        self.stack.pop();
        self.scopes.pop();
    }
}

fn parameters(params: &FormalParameters<'_>) -> Vec<Parameter> {
    params
        .items
        .iter()
        .filter_map(|item| {
            let BindingPattern::BindingIdentifier(id) = &item.pattern else {
                return None;
            };
            let annotation = item
                .type_annotation
                .as_ref()
                .map(|annotation| &annotation.type_annotation);
            Some(Parameter {
                name: id.name.to_string(),
                primitive: matches!(
                    annotation,
                    Some(
                        TSType::TSStringKeyword(_)
                            | TSType::TSNumberKeyword(_)
                            | TSType::TSBooleanKeyword(_)
                    )
                ),
                function: match annotation {
                    Some(TSType::TSFunctionType(_)) => true,
                    Some(TSType::TSTypeReference(reference)) => matches!(
                        &reference.type_name,
                        TSTypeName::IdentifierReference(name) if name.name == "Function"
                    ),
                    _ => false,
                },
            })
        })
        .collect()
}

impl<'a> Visit<'a> for Finder {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        let Some(body) = &function.body else {
            return;
        };
        self.enter(&function.params, &body.statements, body.span, false);
        walk::walk_function(self, function, flags);
        self.leave();
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.enter(
            &arrow.params,
            &arrow.body.statements,
            arrow.body.span,
            arrow.expression,
        );
        walk::walk_arrow_function_expression(self, arrow);
        self.leave();
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        let expression_body = self
            .stack
            .last()
            .is_some_and(|function| function.expression_body);
        // An expression-bodied arrow returns its "statement".
        if !expression_body {
            if statement.span.start <= self.target
                && self.target < statement.span.end
                && let Some(function) = self.stack.last()
            {
                self.params = self.scopes.iter().flatten().cloned().collect();
                self.found = Some((statement.span, function.clone()));
            }
            if let Expression::CallExpression(call) = &statement.expression
                && let Expression::StaticMemberExpression(member) = &call.callee
                && member.property.name == "push"
            {
                let name = match &member.object {
                    Expression::Identifier(id) => Some(id.span.start),
                    Expression::StaticMemberExpression(field)
                        if matches!(field.object, Expression::ThisExpression(_)) =>
                    {
                        Some(field.property.span.start)
                    }
                    _ => None,
                };
                if let Some(name) = name {
                    self.statement_pushes.insert(name as usize);
                }
            }
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        let property = member.property.name.as_str();
        self.members.insert(property.to_string());
        if let Expression::Identifier(object) = &member.object {
            self.dynamic |= match object.name.as_str() {
                "Object" => matches!(
                    property,
                    "keys"
                        | "values"
                        | "entries"
                        | "assign"
                        | "getOwnPropertyDescriptor"
                        | "getOwnPropertyDescriptors"
                        | "getOwnPropertyNames"
                ),
                "JSON" => property == "stringify",
                _ => false,
            };
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        match &member.expression {
            Expression::NumericLiteral(_) => {}
            Expression::StringLiteral(key) => {
                self.members.insert(key.value.to_string());
                self.dynamic = true;
            }
            _ => self.dynamic = true,
        }
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.dynamic |= matches!(id.name.as_str(), "Reflect" | "eval");
        self.references.push((id.name.to_string(), id.span.start));
    }

    // Type positions read no value.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_name(&mut self, _: &TSTypeName<'a>) {}

    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if import.import_kind.is_type() {
            return;
        }
        for specifier in import.specifiers.iter().flatten() {
            let local = match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(named) => {
                    (!named.import_kind.is_type()).then_some(&named.local)
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => Some(&default.local),
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(all) => Some(&all.local),
            };
            if let Some(local) = local {
                self.foreign.insert(local.name.to_string());
            }
        }
    }

    fn visit_ts_import_equals_declaration(&mut self, import: &TSImportEqualsDeclaration<'a>) {
        self.foreign.insert(import.id.name.to_string());
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        self.reshaped = true;
        walk::walk_import_expression(self, import);
    }

    fn visit_decorator(&mut self, decorator: &Decorator<'a>) {
        self.reshaped = true;
        walk::walk_decorator(self, decorator);
    }

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        self.reshaped |= method.computed;
        walk::walk_method_definition(self, method);
    }

    fn visit_property_definition(&mut self, property: &PropertyDefinition<'a>) {
        self.reshaped |= property.computed;
        if let Some(value) = &property.value {
            self.stored.push(value.span());
        }
        walk::walk_property_definition(self, property);
    }

    fn visit_accessor_property(&mut self, property: &AccessorProperty<'a>) {
        self.reshaped = true;
        walk::walk_accessor_property(self, property);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if assignment.left.as_member_expression().is_some() {
            self.stored.push(assignment.right.span());
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        self.dynamic = true;
        walk::walk_for_in_statement(self, statement);
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        self.dynamic |= object
            .properties
            .iter()
            .any(|property| matches!(property, ObjectPropertyKind::SpreadProperty(_)));
        walk::walk_object_expression(self, object);
    }

    fn visit_object_pattern(&mut self, pattern: &ObjectPattern<'a>) {
        self.dynamic |= pattern.rest.is_some();
        walk::walk_object_pattern(self, pattern);
    }

    fn visit_object_assignment_target(&mut self, target: &ObjectAssignmentTarget<'a>) {
        self.dynamic |= target.rest.is_some();
        walk::walk_object_assignment_target(self, target);
    }

    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        match property.key.static_name() {
            Some(name) => {
                self.members.insert(name.to_string());
            }
            None => self.dynamic = true,
        }
        walk::walk_binding_property(self, property);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.members.insert(property.binding.name.to_string());
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_assignment_target_property_property(
        &mut self,
        property: &AssignmentTargetPropertyProperty<'a>,
    ) {
        match property.name.static_name() {
            Some(name) => {
                self.members.insert(name.to_string());
            }
            None => self.dynamic = true,
        }
        walk::walk_assignment_target_property_property(self, property);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(id) = &class.id {
            self.classes.insert(id.name.to_string());
        }
        walk::walk_class(self, class);
    }

    fn visit_new_expression(&mut self, built: &NewExpression<'a>) {
        if let Expression::Identifier(id) = &built.callee {
            self.constructed.insert(id.name.to_string());
        }
        walk::walk_new_expression(self, built);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(id) = &call.callee {
            self.callees.insert(id.span.start);
            self.called.push((id.name.to_string(), call.span.start));
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            let bound = declarator
                .id
                .get_binding_identifiers()
                .iter()
                .map(|id| id.name.to_string())
                .collect();
            self.initializers.push((bound, init.span()));
        }
        if let BindingPattern::BindingIdentifier(id) = &declarator.id {
            self.declared.insert(id.name.to_string());
        }
        walk::walk_variable_declarator(self, declarator);
    }
}

fn word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Byte offsets of `word` as a whole word in `text`.
fn words<'t>(text: &'t str, word: &'t str) -> impl Iterator<Item = usize> + 't {
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(move |&at| {
            !text[..at].ends_with(word_char) && !text[at + word.len()..].starts_with(word_char)
        })
}

/// The owner file with comments blanked: strings stay, so a mention in one
/// still counts.
struct OwnerFile {
    code: String,
    /// The modules the file loads at runtime (`import`, `export .. from`).
    loads: Vec<String>,
    path: PathBuf,
    facts: Finder,
    function: Span,
}

/// What an allow-listed statement does; the old and the new one must agree.
#[derive(PartialEq, Eq)]
enum Effect {
    /// A message or a `push`: nothing later can depend on it.
    Recorded,
    Define {
        target: String,
        key: String,
        value: bool,
        configurable: bool,
    },
}

fn change_is_inert(
    change: &OwnerChange,
    source: &str,
    source_type: SourceType,
    allocator: &Allocator,
) -> bool {
    let lines: Vec<&str> = source.split('\n').collect();
    let (from, to) = change.owner_lines;
    let mut matches = (from..=to.min(lines.len()))
        .filter(|number| *number > 0 && lines[number - 1].trim() == change.line);
    let (Some(changed), None) = (matches.next(), matches.next()) else {
        return false;
    };
    let line_start =
        |number: usize| -> usize { lines[..number - 1].iter().map(|line| line.len() + 1).sum() };
    let parsed = oxc_parser::Parser::new(allocator, source, source_type).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return false;
    }
    let indent = lines[changed - 1].len() - lines[changed - 1].trim_start().len();
    let Ok(target) = u32::try_from(line_start(changed) + indent) else {
        return false;
    };
    let mut finder = Finder::new(target);
    finder.visit_program(&parsed.program);
    let Some((span, function)) = finder.found.clone() else {
        return false;
    };
    let (start, end) = (span.start as usize, span.end as usize);
    // The statement owns its lines.
    let first = source[..start].matches('\n').count() + 1;
    let last = source[..end].matches('\n').count() + 1;
    let before = &source[line_start(first)..start];
    let after = source[end..].split('\n').next().unwrap_or("").trim();
    if !before.trim().is_empty() || !(after.is_empty() || after.starts_with("//")) {
        return false;
    }
    // Exactly one line of the statement was replaced: its added and removed
    // line sit at `changed`, and nothing else changed in or right after it.
    // Otherwise the old statement cannot be rebuilt from this line alone.
    let touched: Vec<usize> = change
        .changed_lines
        .iter()
        .copied()
        .filter(|line| (first..=last + 1).contains(line))
        .collect();
    if touched != [changed, changed] {
        return false;
    }
    let mut code = source.as_bytes().to_vec();
    for comment in &parsed.program.comments {
        for byte in &mut code[comment.span.start as usize..comment.span.end as usize] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    let Ok(code) = String::from_utf8(code) else {
        return false;
    };
    // Nothing after the statement can leave the function early: only a final
    // `return` may follow it.
    let mut tail_end = function.body.end as usize;
    if function.last_is_return
        && let Some(last_statement) = function.statements.last()
        && last_statement.start as usize >= end
    {
        tail_end = last_statement.start as usize;
    }
    let Some(tail) = code.get(end..tail_end) else {
        return false;
    };
    if ["return", "throw"]
        .iter()
        .any(|word| words(tail, word).next().is_some())
    {
        return false;
    }
    let loads = parsed
        .program
        .body
        .iter()
        .filter_map(|statement| match statement {
            Statement::ImportDeclaration(import) if !import.import_kind.is_type() => {
                Some(import.source.value.to_string())
            }
            Statement::ExportNamedDeclaration(export) if !export.export_kind.is_type() => export
                .source
                .as_ref()
                .map(|source| source.value.to_string()),
            Statement::ExportAllDeclaration(export) if !export.export_kind.is_type() => {
                Some(export.source.value.to_string())
            }
            _ => None,
        })
        .collect();
    let file = OwnerFile {
        loads,
        path: change.path.clone(),
        code,
        facts: finder,
        function: function.body,
    };
    let new_statement = lines[first - 1..last].join("\n");
    let old_statement = lines[first - 1..last]
        .iter()
        .enumerate()
        .map(|(index, text)| {
            if first + index == changed {
                change.old_line.as_str()
            } else {
                text
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let effect = |text: &str| {
        let wrapped = format!("async function __ripr() {{\n{text}\n}}");
        let parsed = oxc_parser::Parser::new(allocator, &wrapped, source_type).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [Statement::FunctionDeclaration(function)] = parsed.program.body.as_slice() else {
            return None;
        };
        match function
            .body
            .as_ref()
            .map(|body| body.statements.as_slice())
        {
            Some([Statement::ExpressionStatement(only)]) => file.effect(&only.expression),
            _ => None,
        }
    };
    match (effect(&new_statement), effect(&old_statement)) {
        (Some(new), Some(old)) => new == old,
        _ => false,
    }
}

impl OwnerFile {
    fn parameter(&self, name: &str) -> Option<&Parameter> {
        self.facts
            .params
            .iter()
            .rev()
            .find(|parameter| parameter.name == name)
    }

    /// A value whose evaluation cannot throw, call or write. Under `+` or in
    /// a template (`coerced`) a parameter is converted to a string, which
    /// throws for a `Symbol` or a hostile object unless it is a primitive.
    fn pure(&self, expression: &Expression<'_>, coerced: bool) -> bool {
        match expression {
            Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) => true,
            Expression::Identifier(id) => self.parameter(id.name.as_str()).is_some_and(|param| {
                !coerced || (param.primitive && !self.facts.declared.contains(&param.name))
            }),
            Expression::TemplateLiteral(template) => template
                .expressions
                .iter()
                .all(|part| self.pure(part, true)),
            Expression::BinaryExpression(binary) => {
                binary.operator == BinaryOperator::Addition
                    && self.pure(&binary.left, true)
                    && self.pure(&binary.right, true)
            }
            _ => false,
        }
    }

    fn effect(&self, expression: &Expression<'_>) -> Option<Effect> {
        let Expression::CallExpression(call) = expression else {
            return None;
        };
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return None;
        };
        if call.optional || member.optional {
            return None;
        }
        let method = member.property.name.as_str();
        let pure_arguments = |coerced: bool| {
            call.arguments.iter().all(|argument| {
                argument
                    .as_expression()
                    .is_some_and(|value| self.pure(value, coerced))
            })
        };
        let recorded = match &member.object {
            Expression::Identifier(object) if object.name == "console" => {
                // A `%s` format converts the arguments that follow it.
                let formats = call.arguments.len() > 1
                    && !matches!(call.arguments.first(),
                        Some(Argument::StringLiteral(first)) if !first.value.contains('%'));
                CONSOLE_WRITERS.contains(&method)
                    && pure_arguments(formats)
                    && self.console_is_plain()
            }
            Expression::Identifier(object) if object.name == "Object" => {
                return (method == "defineProperty")
                    .then(|| self.unread_definition(call))
                    .flatten();
            }
            Expression::Identifier(array) => {
                method == "push"
                    && pure_arguments(false)
                    && self.parameter(array.name.as_str()).is_none()
                    && self.array_is_only_pushed(array.name.as_str(), false)
            }
            Expression::StaticMemberExpression(field) => {
                method == "push"
                    && matches!(field.object, Expression::ThisExpression(_))
                    && pure_arguments(false)
                    && self.array_is_only_pushed(field.property.name.as_str(), true)
            }
            _ => false,
        };
        recorded.then_some(Effect::Recorded)
    }

    /// Every `console` in the file is a call of a plain writer.
    fn console_is_plain(&self) -> bool {
        words(&self.code, "console").all(|at| {
            self.code[at + "console".len()..]
                .strip_prefix('.')
                .is_some_and(|tail| {
                    CONSOLE_WRITERS.iter().any(|writer| {
                        tail.strip_prefix(writer)
                            .is_some_and(|rest| rest.starts_with('('))
                    })
                })
        })
    }

    /// `name` is declared once as `[]`, is not exported, and the file does
    /// nothing else with it but `push` as a whole statement, so neither its
    /// elements nor its length are read.
    fn array_is_only_pushed(&self, name: &str, field: bool) -> bool {
        let code = self.code.as_str();
        if self.facts.dynamic || words(code, "extends").next().is_some() {
            return false;
        }
        // A field stays inside the instance only while `this` is nothing but
        // a member base, and no instance is built here to be read elsewhere.
        if field
            && (!words(code, "this").all(|at| code[at + 4..].starts_with('.'))
                || self.facts.instances_may_be_reshaped()
                || self.facts.members.contains("constructor")
                || !self.facts.classes.is_disjoint(&self.facts.constructed))
        {
            return false;
        }
        let mut declarations = 0usize;
        let uses = words(code, name).all(|at| {
            if self.facts.statement_pushes.contains(&at) {
                return true;
            }
            let before = &code[..at];
            let mut rest = code[at + name.len()..]
                .trim_start_matches(['!', '?'])
                .trim_start();
            if rest.starts_with(':') {
                let line = rest.split('\n').next().unwrap_or("");
                rest = line.find(" = ").map_or("", |found| &rest[found + 1..]);
            }
            let empty = rest
                .strip_prefix('=')
                .map(str::trim_start)
                .and_then(|value| value.strip_prefix("[]"))
                .is_some_and(|tail| {
                    let tail = tail.trim_start_matches([' ', '\t']);
                    tail.is_empty() || tail.starts_with(['\n', ';', '}', '/'])
                });
            declarations += 1;
            let declared_here = if field {
                before.ends_with("this.") || !before.ends_with('.')
            } else {
                before
                    .trim_end()
                    .strip_suffix("const")
                    .is_some_and(|head| !head.trim_end().ends_with("export"))
            };
            empty && declared_here
        });
        uses && declarations == 1
    }

    /// `Object.defineProperty(fn, 'name', { get | value, configurable: true })`
    /// on a function parameter, where no line reads a debug name back.
    fn unread_definition(&self, call: &CallExpression<'_>) -> Option<Effect> {
        let [
            Argument::Identifier(target),
            Argument::StringLiteral(key),
            Argument::ObjectExpression(descriptor),
        ] = call.arguments.as_slice()
        else {
            return None;
        };
        let (target, key) = (target.name.as_str(), key.value.as_str());
        let parameter = self.parameter(target)?;
        let is_function = parameter.function
            || self.facts.called.iter().any(|(name, at)| {
                name == target && self.function.start <= *at && *at < self.function.end
            });
        if !is_function || !DEBUG_NAME_KEYS.contains(&key) {
            return None;
        }
        let (mut getter, mut value, mut configurable) = (false, false, false);
        let well_formed = descriptor.properties.iter().all(|property| {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return false;
            };
            if property.kind != PropertyKind::Init || property.computed || property.method {
                return false;
            }
            match property.key.static_name().as_deref() {
                Some("get") => {
                    getter = true;
                    // Runs only when the property is read, which nothing does.
                    matches!(&property.value, Expression::ArrowFunctionExpression(arrow)
                        if arrow.expression && !arrow.r#async && arrow.params.items.is_empty())
                }
                Some("value") => {
                    value = true;
                    self.pure(&property.value, false)
                }
                Some("configurable") => {
                    configurable = true;
                    matches!(&property.value, Expression::BooleanLiteral(flag) if flag.value)
                }
                _ => false,
            }
        });
        let unread = !self.facts.dynamic
            && !self.facts.reads_a_debug_name()
            && words(&self.code, "defineProperty").count() == 1
            && self.loads.iter().all(|load| {
                sibling_source(&self.path, load)
                    .is_some_and(|(path, source)| !module_reads_a_debug_name(&path, &source))
            });
        (well_formed && getter != value && unread).then(|| Effect::Define {
            target: target.to_string(),
            key: key.to_string(),
            value,
            configurable,
        })
    }
}

/// `true` unless the module parses and reads no `.name` / `.displayName`.
fn module_reads_a_debug_name(path: &Path, source: &str) -> bool {
    let source_type = source_type_for(path);
    parse_on_worker(path, source, move |_, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return true;
        }
        let mut finder = Finder::new(u32::MAX);
        finder.visit_program(&parsed.program);
        finder.dynamic || finder.reads_a_debug_name()
    })
    .unwrap_or(true)
}

/// The file and text of a relative module the owner file loads; `None` for a
/// package or a specifier that names no file beside it.
fn sibling_source(owner: &Path, specifier: &str) -> Option<(PathBuf, String)> {
    if !specifier.starts_with('.') {
        return None;
    }
    let base = owner.parent()?.join(specifier);
    let base = base.to_str()?;
    let stem = base.strip_suffix(".js").unwrap_or(base);
    ["", ".ts", ".tsx", ".js", ".mjs", "/index.ts", "/index.js"]
        .iter()
        .find_map(|suffix| {
            let path = PathBuf::from(format!("{stem}{suffix}"));
            super::read_source_text(&path).map(|source| (path, source))
        })
}
