//! Whether evaluating an expression only computes a value (#18936).
//!
//! An assertion that never sees the changed result can still tell two
//! versions apart when the replaced expression did something else as well:
//! wrote a counter, called a spy. [`effect_free_parameter_read`] accepts an
//! expression made of names, literals, member reads, operators and known
//! reading calls, and lists every name the module has to answer for.
//! [`only_reads_whole`] then checks those names: a regex is a plain module
//! constant, a global is not rebound, and a called function resolves to one
//! declaration of the workspace whose body holds nothing but reads.

use super::returned_literal_pin_guard::{module_regex_const, text_after_mentions};
use super::*;
use oxc_ast::ast::{
    AssignmentTargetPropertyIdentifier, BindingIdentifier, CallExpression, ChainElement,
    FormalParameters, FunctionBody, ImportDeclarationSpecifier, SimpleAssignmentTarget,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::{
    operator::{BinaryOperator, LogicalOperator, UnaryOperator},
    scope::ScopeFlags,
};
use std::collections::HashMap;

/// Methods that only read their receiver and arguments.
pub(super) const READING_METHODS: [&str; 10] = [
    "startsWith",
    "endsWith",
    "includes",
    "indexOf",
    "has",
    "trim",
    "toLowerCase",
    "toUpperCase",
    "slice",
    "charAt",
];

/// Calls on a global that only read their arguments, spelled whole.
const STATIC_READS: [&str; 7] = [
    "Array.isArray",
    "Number.isInteger",
    "Object.keys",
    "Object.getPrototypeOf",
    "Object.prototype.toString.call",
    "Number.isNaN",
    "Number.isFinite",
];

/// How many imports and calls deep a called function is followed.
const MAX_CALL_DEPTH: usize = 8;

/// The names an accepted expression reads through.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Reads {
    /// Every identifier read as a value.
    names: Vec<String>,
    /// Receivers of `.test(...)`.
    pub(super) regexes: Vec<String>,
    /// Functions called by a bare name.
    pub(super) callees: Vec<String>,
    /// Globals a [`STATIC_READS`] call starts from.
    pub(super) globals: Vec<String>,
    /// The callees whose result is taken to be `true` or `false`; their
    /// bodies must return nothing else.
    pub(super) boolean_callees: Vec<String>,
}

impl Reads {
    pub(super) fn extend(&mut self, other: Reads) {
        self.names.extend(other.names);
        self.regexes.extend(other.regexes);
        self.callees.extend(other.callees);
        self.globals.extend(other.globals);
        self.boolean_callees.extend(other.boolean_callees);
    }
}

/// The sources a called function may be declared in.
pub(super) struct CalleeModules<'a> {
    pub(super) sources: &'a HashMap<PathBuf, String>,
    pub(super) changed_paths: &'a [PathBuf],
    pub(super) alias_map: Option<&'a TsAliasMap>,
    pub(super) root: &'a Path,
}

/// `Some` when evaluating `text` only computes a value, as far as the
/// expression itself shows, and reads at least one of the owner's
/// parameters. The caller checks the listed names with [`only_reads_whole`].
pub(super) fn effect_free_parameter_read(owner: &TypeScriptOwner, text: &str) -> Option<Reads> {
    let params = owner.params.clone();
    super::parse::parse_on_worker(&owner.file, text, move |file, text, allocator| {
        let expression = Parser::new(allocator, text, super::source_type_for(file))
            .parse_expression()
            .ok()?;
        let mut reads = Reads::default();
        (reads.expression(&expression)
            && reads.names.iter().any(|name| params.contains(name))
            // A parameter called or used as a global is the caller's own.
            && !reads
                .callees
                .iter()
                .chain(&reads.globals)
                .any(|name| params.contains(name)))
        .then_some(reads)
    })
    .ok()?
}

/// Whether every name in `reads`, looked up in `module` (the text of
/// `file`), only reads as well.
pub(super) fn only_reads_whole(
    reads: &Reads,
    file: &Path,
    module: &str,
    modules: &CalleeModules<'_>,
) -> bool {
    reads
        .regexes
        .iter()
        .all(|name| module_regex_const(module, name))
        && answers_for(reads, file, module, modules, MAX_CALL_DEPTH)
}

/// Whether the called functions and globals of `reads` are what they look
/// like in `module`.
fn answers_for(
    reads: &Reads,
    file: &Path,
    module: &str,
    modules: &CalleeModules<'_>,
    depth: usize,
) -> bool {
    if reads.callees.is_empty() && reads.globals.is_empty() {
        return true;
    }
    let wanted = reads.clone();
    let Some(found) = super::parse::parse_on_worker(file, module, move |file, text, allocator| {
        read_module(&wanted, file, text, allocator)
    })
    .ok()
    .flatten() else {
        return false;
    };
    let boolean = |name: &String| reads.boolean_callees.contains(name);
    found.into_iter().all(|(called, callee)| match callee {
        Callee::Here { mut body, booleans } => {
            if boolean(&called) {
                let Some(booleans) = booleans else {
                    return false;
                };
                body.boolean_callees = booleans;
            }
            depth > 0
                && body
                    .regexes
                    .iter()
                    .all(|name| module_regex_const(module, name))
                && answers_for(&body, file, module, modules, depth - 1)
        }
        Callee::Imported { name, from } => {
            depth > 0
                && modules.exported(file, &from).is_some_and(|(file, module)| {
                    let wanted = Reads {
                        boolean_callees: if boolean(&called) {
                            vec![name.clone()]
                        } else {
                            Vec::new()
                        },
                        callees: vec![name],
                        ..Reads::default()
                    };
                    answers_for(&wanted, file, module, modules, depth - 1)
                })
        }
    })
}

impl CalleeModules<'_> {
    /// The one unchanged source `from` names when imported by `importer`.
    fn exported(&self, importer: &Path, from: &str) -> Option<(&PathBuf, &String)> {
        let module =
            normalized_relative_import_module(importer, from, self.alias_map, Some(self.root))?;
        let mut found = self
            .sources
            .iter()
            .filter(|(path, _)| normalized_module_path(path) == module);
        let (path, text) = found.next()?;
        let changed = normalized_path(path);
        (found.next().is_none()
            && !self
                .changed_paths
                .iter()
                .any(|path| normalized_path(path) == changed))
        .then_some((path, text))
    }
}

/// Where a called function is declared.
enum Callee {
    /// In the module read.
    Here {
        /// What its body reads.
        body: Reads,
        /// `Some` when it only ever returns a boolean, with the functions
        /// that rests on.
        booleans: Option<Vec<String>>,
    },
    Imported {
        name: String,
        from: String,
    },
}

/// One [`Callee`] per called function of `reads`. `None` when a name is
/// bound more than once, written to, or declared in a form not read here.
fn read_module(
    reads: &Reads,
    file: &Path,
    text: &str,
    allocator: &Allocator,
) -> Option<Vec<(String, Callee)>> {
    let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let mut bindings = Bindings::default();
    bindings.visit_program(&parsed.program);
    let code = ts_mask_literals_and_comments(text);
    if reads.globals.iter().any(|name| bindings.count(name) > 0) || replaces_a_static_read(&code) {
        return None;
    }
    reads
        .callees
        .iter()
        .map(|name| {
            if bindings.count(name) != 1 {
                return None;
            }
            parsed
                .program
                .body
                .iter()
                .find_map(|statement| declared_callee(statement, name))?
                .map(|callee| (name.clone(), callee))
        })
        .collect()
}

/// The callee `statement` declares or imports as `name`: outer `None` when it
/// does neither, inner `None` when the form is not read here.
fn declared_callee(statement: &Statement<'_>, name: &str) -> Option<Option<Callee>> {
    if let Statement::ImportDeclaration(import) = statement {
        return import.specifiers.iter().flatten().find_map(|specifier| {
            if specifier.local().name != name {
                return None;
            }
            Some(match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(named)
                    if named.imported.name() == name =>
                {
                    Some(Callee::Imported {
                        name: name.to_string(),
                        from: import.source.value.to_string(),
                    })
                }
                _ => None,
            })
        });
    }
    let declaration = match statement {
        Statement::ExportNamedDeclaration(export) => export.declaration.as_ref()?,
        _ => statement.as_declaration()?,
    };
    match declaration {
        Declaration::FunctionDeclaration(function)
            if function.id.as_ref().is_some_and(|id| id.name == name) =>
        {
            // An overload signature has no body.
            let body = function.body.as_ref()?;
            Some(
                (!function.r#async && !function.generator)
                    .then(|| body_reads(&function.params, body, false))
                    .flatten(),
            )
        }
        Declaration::VariableDeclaration(variable) => {
            let declarator = variable.declarations.iter().find(|declarator| {
                declarator
                    .id
                    .get_binding_identifiers()
                    .iter()
                    .any(|id| id.name == name)
            })?;
            Some(match &declarator.init {
                Some(Expression::ArrowFunctionExpression(arrow))
                    if variable.kind == VariableDeclarationKind::Const && !arrow.r#async =>
                {
                    body_reads(&arrow.params, &arrow.body, arrow.expression)
                }
                _ => None,
            })
        }
        _ => None,
    }
}

/// What a function body reads, when it does nothing else: plain parameters,
/// `const` locals, `if` and `return`. `concise` is an arrow without braces,
/// whose one expression is what it returns.
fn body_reads(
    params: &FormalParameters<'_>,
    body: &FunctionBody<'_>,
    concise: bool,
) -> Option<Callee> {
    let mut reads = Reads::default();
    let mut locals = Vec::new();
    if params.rest.is_some() {
        return None;
    }
    for param in &params.items {
        if param.initializer.is_some() || !param.decorators.is_empty() {
            return None;
        }
        locals.push(param.pattern.get_binding_identifier()?.name.to_string());
    }
    (body.directives.is_empty()
        && body
            .statements
            .iter()
            .all(|statement| reads.statement(statement, &mut locals))
        // A parameter or local called, tested or used as a global is not the
        // module's own.
        && !reads
            .callees
            .iter()
            .chain(&reads.globals)
            .chain(&reads.regexes)
            .any(|name| locals.contains(name)))
    .then(|| Callee::Here {
        body: reads,
        booleans: boolean_returns(&body.statements, concise),
    })
}

/// The functions `statements` rest on to always return a boolean; `None` when
/// they may return anything else, or end without a `return`.
fn boolean_returns(statements: &[Statement<'_>], concise: bool) -> Option<Vec<String>> {
    fn all(statement: &Statement<'_>, callees: &mut Vec<String>) -> bool {
        match statement {
            Statement::BlockStatement(block) => {
                block.body.iter().all(|statement| all(statement, callees))
            }
            Statement::IfStatement(branch) => {
                all(&branch.consequent, callees)
                    && branch
                        .alternate
                        .as_ref()
                        .is_none_or(|alternate| all(alternate, callees))
            }
            Statement::ReturnStatement(statement) => statement
                .argument
                .as_ref()
                .is_some_and(|value| gives_a_boolean(value, callees)),
            // A concise arrow body.
            Statement::ExpressionStatement(statement) => {
                gives_a_boolean(&statement.expression, callees)
            }
            _ => true,
        }
    }
    let mut callees = Vec::new();
    let ends = concise || matches!(statements.last(), Some(Statement::ReturnStatement(_)));
    (ends
        && statements
            .iter()
            .all(|statement| all(statement, &mut callees)))
    .then_some(callees)
}

/// Whether `expression` only ever gives `true` or `false`. A function called
/// by name is taken to, and listed in `callees` for the caller to check.
pub(super) fn gives_a_boolean(expression: &Expression<'_>, callees: &mut Vec<String>) -> bool {
    match expression {
        Expression::BooleanLiteral(_) => true,
        Expression::ParenthesizedExpression(inner) => gives_a_boolean(&inner.expression, callees),
        Expression::UnaryExpression(unary) => unary.operator == UnaryOperator::LogicalNot,
        Expression::BinaryExpression(binary) => {
            binary.operator.is_equality()
                || binary.operator.is_compare()
                || matches!(
                    binary.operator,
                    BinaryOperator::In | BinaryOperator::Instanceof
                )
        }
        Expression::LogicalExpression(logical) => {
            logical.operator != LogicalOperator::Coalesce
                && gives_a_boolean(&logical.left, callees)
                && gives_a_boolean(&logical.right, callees)
        }
        Expression::CallExpression(call) => match &call.callee {
            Expression::Identifier(name) => {
                callees.push(name.name.to_string());
                true
            }
            Expression::StaticMemberExpression(member) => {
                static_path(member).is_some_and(|path| {
                    STATIC_READS.contains(&path.as_str())
                        && (path.starts_with("Number.is") || path == "Array.isArray")
                }) || (member.property.name == "test"
                    // [`only_reads_whole`] holds the name to a regex.
                    && matches!(
                        member.object,
                        Expression::Identifier(_) | Expression::RegExpLiteral(_)
                    ))
            }
            _ => false,
        },
        _ => false,
    }
}

impl Reads {
    fn statement(&mut self, statement: &Statement<'_>, locals: &mut Vec<String>) -> bool {
        match statement {
            Statement::BlockStatement(block) => block
                .body
                .iter()
                .all(|statement| self.statement(statement, locals)),
            // A concise arrow body is one expression statement.
            Statement::ExpressionStatement(statement) => self.expression(&statement.expression),
            Statement::ReturnStatement(statement) => statement
                .argument
                .as_ref()
                .is_none_or(|value| self.expression(value)),
            Statement::IfStatement(branch) => {
                self.expression(&branch.test)
                    && self.statement(&branch.consequent, locals)
                    && branch
                        .alternate
                        .as_ref()
                        .is_none_or(|alternate| self.statement(alternate, locals))
            }
            Statement::VariableDeclaration(variable) => {
                variable.kind == VariableDeclarationKind::Const
                    && variable.declarations.iter().all(|declarator| {
                        let Some(id) = declarator.id.get_binding_identifier() else {
                            return false;
                        };
                        locals.push(id.name.to_string());
                        declarator
                            .init
                            .as_ref()
                            .is_some_and(|init| self.expression(init))
                    })
            }
            _ => false,
        }
    }

    fn expression(&mut self, expression: &Expression<'_>) -> bool {
        match expression {
            Expression::Identifier(name) => {
                self.names.push(name.name.to_string());
                true
            }
            Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::StringLiteral(_) => true,
            Expression::StaticMemberExpression(member) => self.expression(&member.object),
            Expression::ParenthesizedExpression(inner) => self.expression(&inner.expression),
            Expression::TSAsExpression(inner) => self.expression(&inner.expression),
            Expression::TSNonNullExpression(inner) => self.expression(&inner.expression),
            Expression::UnaryExpression(unary) => {
                !matches!(unary.operator, UnaryOperator::Delete) && self.expression(&unary.argument)
            }
            Expression::BinaryExpression(binary) => {
                self.expression(&binary.left) && self.expression(&binary.right)
            }
            Expression::LogicalExpression(logical) => {
                self.expression(&logical.left) && self.expression(&logical.right)
            }
            Expression::ConditionalExpression(choice) => {
                self.expression(&choice.test)
                    && self.expression(&choice.consequent)
                    && self.expression(&choice.alternate)
            }
            Expression::ChainExpression(chain) => match &chain.expression {
                ChainElement::CallExpression(call) => self.reading_call(call),
                ChainElement::StaticMemberExpression(member) => self.expression(&member.object),
                _ => false,
            },
            Expression::CallExpression(call) => self.reading_call(call),
            _ => false,
        }
    }

    fn reading_call(&mut self, call: &CallExpression<'_>) -> bool {
        self.reading_callee(&call.callee)
            && call.arguments.iter().all(|argument| {
                argument
                    .as_expression()
                    .is_some_and(|argument| self.expression(argument))
            })
    }

    fn reading_callee(&mut self, callee: &Expression<'_>) -> bool {
        let callee = match callee {
            Expression::Identifier(name) => {
                self.callees.push(name.name.to_string());
                return true;
            }
            Expression::StaticMemberExpression(callee) => callee,
            _ => return false,
        };
        if let Some(path) = static_path(callee)
            && STATIC_READS.contains(&path.as_str())
        {
            let global = path.split('.').next().unwrap_or_default();
            self.globals.push(global.to_string());
            return true;
        }
        let method = callee.property.name.as_str();
        if method != "test" {
            return READING_METHODS.contains(&method) && self.expression(&callee.object);
        }
        match &callee.object {
            Expression::Identifier(name) => {
                self.regexes.push(name.name.to_string());
                true
            }
            Expression::RegExpLiteral(_) => true,
            _ => false,
        }
    }
}

/// `a.b.c` when the member chain is names all the way down.
fn static_path(member: &oxc_ast::ast::StaticMemberExpression<'_>) -> Option<String> {
    let object = match &member.object {
        Expression::Identifier(name) => name.name.to_string(),
        Expression::StaticMemberExpression(inner) => static_path(inner)?,
        _ => return None,
    };
    Some(format!("{object}.{}", member.property.name))
}

/// Every name a module binds, at any depth, and once more for every plain
/// name it writes to.
#[derive(Default)]
pub(super) struct Bindings {
    pub(super) names: Vec<String>,
}

impl Bindings {
    fn count(&self, name: &str) -> usize {
        self.names.iter().filter(|bound| *bound == name).count()
    }
}

impl<'a> Visit<'a> for Bindings {
    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.names.push(name.name.to_string());
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(name) = target {
            self.names.push(name.name.to_string());
        }
        walk::walk_simple_assignment_target(self, target);
    }

    // `({ name } = ..)`.
    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.names.push(property.binding.name.to_string());
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        // An overload signature names the one implementation.
        if function.body.is_some() {
            walk::walk_function(self, function, flags);
        }
    }
}

/// `true` when the file may give a [`STATIC_READS`] call another meaning:
/// `Object.keys = ..`, `Object['keys'] = ..`, `Object.assign(Object, ..)`,
/// `Reflect.set(Object, ..)`, or a write through the global object. A bare
/// `typeof globalThis`, as in `keyof typeof globalThis`, writes nothing.
pub(super) fn replaces_a_static_read(code: &str) -> bool {
    let packed: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    STATIC_READS.iter().any(|path| {
        let global = path.split('.').next().unwrap_or(path);
        packed.match_indices(path).any(|(at, path)| {
            packed.get(at + path.len()..).is_some_and(|rest| {
                (rest.starts_with('=') && !rest.starts_with("=="))
                    || ["||=", "&&=", "??="]
                        .iter()
                        .any(|write| rest.starts_with(write))
            })
        }) || text_after_mentions(&packed, global).any(|rest| rest.starts_with('['))
            || packed.contains(&format!("assign({global},"))
    }) || ["global.", "window.", "Reflect."]
        .iter()
        .any(|word| packed.contains(word))
        || packed.match_indices("globalThis").any(|(at, word)| {
            let named_only = packed.get(..at).is_some_and(|b| b.ends_with("typeof"))
                && packed
                    .get(at + word.len()..)
                    .is_some_and(|rest| !rest.starts_with(['.', '[']));
            !named_only
        })
}
