//! #23134: the message the project's own error class gives an edited throw.
//!
//! `throw new NotFoundError('low')` says nothing about the thrown message
//! until the class is read: `constructor(id) { super('too low') }` hides the
//! argument, and a test that checks the message passes on both versions.
//! This reader computes the message from the literal arguments of both
//! versions, through the class and the classes it extends, in the owner's
//! file or behind relative imports.
//!
//! It follows strings, parameters and their defaults, `+`, templates, `??`
//! and `||`, `toLowerCase()`, `toUpperCase()` and `trim()` of ASCII text, a
//! `message` field or parameter property, and a constructor whose other
//! statements only store values. Anything else (another call, a branch, an
//! accessor, a decorator, a package import) gives `None`, and the caller keeps
//! the reading it had.

use super::super::setup_file_mocks::{join_normalized, module_file_candidates, parent_dir};
use super::*;
use oxc_ast::ast::{
    Argument, AssignmentTarget, BinaryOperator, BindingPattern, CallExpression, Class,
    ClassElement, Declaration, ExportDefaultDeclarationKind, FormalParameters,
    ImportDeclarationSpecifier, LogicalOperator, MethodDefinitionKind, ObjectPropertyKind, Program,
    PropertyKey, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::BTreeMap;

/// Longest way followed through `extends` and imports; a longer one refuses.
const MAX_STEPS: usize = 8;

/// The messages of the errors thrown by `old` and `new`, two `throw`
/// statements that construct the same class of the project. `read` gives the
/// text of a workspace file.
pub(super) fn own_error_messages(
    file: &Path,
    old: &str,
    new: &str,
    read: &dyn Fn(&Path) -> Option<String>,
) -> Option<(String, String)> {
    let (old_class, old_arguments) = thrown_construction(file, old)?;
    let (new_class, new_arguments) = thrown_construction(file, new)?;
    if old_class != new_class || BUILTIN_ERROR_CLASSES.contains(&new_class.as_str()) {
        return None;
    }
    Some((
        constructed_message(file, &old_class, old_arguments, read)?,
        constructed_message(file, &new_class, new_arguments, read)?,
    ))
}

/// What is known of a value a constructor receives.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Text(String),
    /// Not passed, or `undefined`.
    Missing,
    Unknown,
}

/// Where a class name leads from one module.
enum Step {
    /// The message of a built-in error.
    Message(String),
    /// The class extends `class` of the same module.
    Base {
        class: String,
        arguments: Vec<Value>,
        message: Option<String>,
    },
    /// The class comes from the module `specifier` under the name `exported`.
    Import { specifier: String, exported: String },
}

fn thrown_construction(file: &Path, statement: &str) -> Option<(String, Vec<Value>)> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, statement, source_type_for(file)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let [Statement::ThrowStatement(throw)] = parsed.program.body.as_slice() else {
        return None;
    };
    let Expression::NewExpression(new) = throw.argument.get_inner_expression() else {
        return None;
    };
    let Expression::Identifier(class) = &new.callee else {
        return None;
    };
    let scope = BTreeMap::new();
    Some((
        class.name.to_string(),
        values(&new.arguments, &scope, false)?,
    ))
}

fn constructed_message(
    file: &Path,
    class: &str,
    arguments: Vec<Value>,
    read: &dyn Fn(&Path) -> Option<String>,
) -> Option<String> {
    let mut path = file.to_string_lossy().replace('\\', "/");
    let mut source = read(file)?;
    let mut name = class.to_string();
    let mut arguments = arguments;
    // The name is one the module exports, not one its own code uses.
    let mut exported = false;
    // The most derived class that sets `message` itself has the last word.
    let mut own_message: Option<String> = None;
    for _ in 0..MAX_STEPS {
        let (wanted, passed) = (name.clone(), arguments.clone());
        let step = parse_on_worker(Path::new(&path), &source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            step(&parsed.program, &wanted, exported, passed)
        })
        .ok()
        .flatten()?;
        match step {
            Step::Message(message) => return Some(own_message.unwrap_or(message)),
            Step::Base {
                class,
                arguments: passed,
                message,
            } => {
                own_message = own_message.or(message);
                name = class;
                arguments = passed;
                exported = false;
            }
            Step::Import {
                specifier,
                exported: remote,
            } => {
                if !specifier.starts_with('.') {
                    return None;
                }
                let target = join_normalized(parent_dir(&path), &specifier)?;
                (path, source) =
                    module_file_candidates(&target)
                        .into_iter()
                        .find_map(|candidate| {
                            let text = read(Path::new(&candidate))?;
                            Some((candidate, text))
                        })?;
                name = remote;
                exported = true;
            }
        }
    }
    None
}

fn step(program: &Program<'_>, name: &str, exported: bool, arguments: Vec<Value>) -> Option<Step> {
    let local = if exported {
        match exported_binding(program, name)? {
            Exported::Local(local) => local,
            Exported::From { specifier, name } => {
                return Some(Step::Import {
                    specifier,
                    exported: name,
                });
            }
        }
    } else {
        name.to_string()
    };
    let bindings = Bindings::of(program, &local);
    if bindings.written {
        return None;
    }
    if bindings.bound == 0 {
        // The global of that name.
        return BUILTIN_ERROR_CLASSES
            .contains(&local.as_str())
            .then_some(())
            .and_then(|()| match arguments.into_iter().next() {
                Some(Value::Text(message)) => Some(Step::Message(message)),
                Some(Value::Missing) | None => Some(Step::Message(String::new())),
                Some(Value::Unknown) => None,
            });
    }
    if bindings.bound != 1 {
        return None;
    }
    if let Some((specifier, exported)) = imported_from(program, &local) {
        return Some(Step::Import {
            specifier,
            exported,
        });
    }
    class_step(declared_class(program, &local)?, arguments)
}

/// How often a file binds a name, and whether it writes to it or to one of
/// its members (`NotFoundError.prototype.message = ..`).
pub(in super::super) struct Bindings<'n> {
    name: &'n str,
    pub(in super::super) bound: usize,
    pub(in super::super) written: bool,
}

impl<'a> Visit<'a> for Bindings<'_> {
    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.bound += usize::from(identifier.name == self.name);
    }

    fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
        self.written |= match target {
            AssignmentTarget::AssignmentTargetIdentifier(id) => id.name == self.name,
            AssignmentTarget::StaticMemberExpression(member) => self.leads_to_name(&member.object),
            AssignmentTarget::ComputedMemberExpression(member) => {
                self.leads_to_name(&member.object)
            }
            _ => false,
        };
        walk::walk_assignment_target(self, target);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // `Object.defineProperty(NotFoundError.prototype, "message", ..)`.
        self.written |= matches!(&call.callee, Expression::StaticMemberExpression(callee)
            if matches!(&callee.object, Expression::Identifier(object)
                if matches!(object.name.as_str(), "Object" | "Reflect"))
                && matches!(callee.property.name.as_str(),
                    "assign" | "defineProperty" | "defineProperties" | "set"))
            && call
                .arguments
                .first()
                .and_then(Argument::as_expression)
                .is_some_and(|target| self.leads_to_name(target));
        walk::walk_call_expression(self, call);
    }

    // Types share no names with values.
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &oxc_ast::ast::TSInterfaceDeclaration<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, _: &oxc_ast::ast::TSTypeAliasDeclaration<'a>) {}
}

impl<'n> Bindings<'n> {
    pub(in super::super) fn of(program: &Program<'_>, name: &'n str) -> Self {
        let mut bindings = Self {
            name,
            bound: 0,
            written: false,
        };
        bindings.visit_program(program);
        bindings
    }

    fn leads_to_name(&self, expression: &Expression<'_>) -> bool {
        match expression.get_inner_expression() {
            Expression::Identifier(id) => id.name == self.name,
            Expression::StaticMemberExpression(member) => self.leads_to_name(&member.object),
            _ => false,
        }
    }
}

fn imported_from(program: &Program<'_>, local: &str) -> Option<(String, String)> {
    program.body.iter().find_map(|statement| {
        let Statement::ImportDeclaration(import) = statement else {
            return None;
        };
        let specifier = import.source.value.to_string();
        import
            .specifiers
            .iter()
            .flatten()
            .find_map(|binding| match binding {
                ImportDeclarationSpecifier::ImportSpecifier(named) if named.local.name == local => {
                    Some((specifier.clone(), named.imported.name().to_string()))
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(default)
                    if default.local.name == local =>
                {
                    Some((specifier.clone(), "default".to_string()))
                }
                _ => None,
            })
    })
}

enum Exported {
    Local(String),
    From { specifier: String, name: String },
}

/// What the module's export `name` stands for. `None` for `export *`.
fn exported_binding(program: &Program<'_>, name: &str) -> Option<Exported> {
    program.body.iter().find_map(|statement| match statement {
        Statement::ExportNamedDeclaration(export) => {
            if let Some(Declaration::ClassDeclaration(class)) = &export.declaration {
                return class
                    .id
                    .as_ref()
                    .filter(|id| id.name == name)
                    .map(|id| Exported::Local(id.name.to_string()));
            }
            let specifier = export
                .specifiers
                .iter()
                .find(|specifier| specifier.exported.name() == name)?;
            let local = specifier.local.name().to_string();
            Some(match &export.source {
                Some(source) => Exported::From {
                    specifier: source.value.to_string(),
                    name: local,
                },
                None => Exported::Local(local),
            })
        }
        Statement::ExportDefaultDeclaration(export) if name == "default" => {
            match &export.declaration {
                ExportDefaultDeclarationKind::ClassDeclaration(class) => class
                    .id
                    .as_ref()
                    .map(|id| Exported::Local(id.name.to_string())),
                ExportDefaultDeclarationKind::Identifier(id) => {
                    Some(Exported::Local(id.name.to_string()))
                }
                _ => None,
            }
        }
        _ => None,
    })
}

/// The class the module declares at its top level under `name`.
pub(in super::super) fn declared_class<'p, 'a>(
    program: &'p Program<'a>,
    name: &str,
) -> Option<&'p Class<'a>> {
    program
        .body
        .iter()
        .filter_map(|statement| match statement {
            Statement::ClassDeclaration(class) => Some(&**class),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::ClassDeclaration(class)) => Some(&**class),
                _ => None,
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::ClassDeclaration(class) => Some(&**class),
                _ => None,
            },
            _ => None,
        })
        .find(|class| class.id.as_ref().is_some_and(|id| id.name == name))
}

/// The base class of `class` with the arguments it gets, and the message
/// `class` sets itself.
fn class_step(class: &Class<'_>, arguments: Vec<Value>) -> Option<Step> {
    let Some(Expression::Identifier(base)) = &class.super_class else {
        return None;
    };
    if !class.decorators.is_empty() {
        return None;
    }
    let mut message = None;
    let mut constructor = None;
    for element in &class.body.body {
        match element {
            ClassElement::MethodDefinition(method) => match method.kind {
                // Overload signatures have no body.
                MethodDefinitionKind::Constructor => {
                    if method.value.body.is_some() {
                        constructor = Some(&method.value);
                    }
                }
                _ if method.r#static => {}
                _ if !method.decorators.is_empty() || key_may_be_message(&method.key) => {
                    return None;
                }
                _ => {}
            },
            ClassElement::PropertyDefinition(property) if property.declare || property.r#static => {
            }
            ClassElement::PropertyDefinition(property) => {
                if !property.decorators.is_empty()
                    || !property.value.as_ref().is_none_or(stores_only)
                {
                    return None;
                }
                if key_is_message(&property.key) {
                    let value = property.value.as_ref()?;
                    let Value::Text(text) = value_of(value, &BTreeMap::new()) else {
                        return None;
                    };
                    message = Some(text);
                } else if property.computed {
                    return None;
                }
            }
            ClassElement::TSIndexSignature(_) => {}
            _ => return None,
        }
    }
    let class = base.name.to_string();
    let Some(constructor) = constructor else {
        return Some(Step::Base {
            class,
            arguments,
            message,
        });
    };
    let mut scope = BTreeMap::new();
    let property = bind_parameters(&constructor.params, &arguments, &mut scope)?;
    if let Some(value) = property {
        let Value::Text(text) = value else {
            return None;
        };
        message = Some(text);
    }
    let mut run = ConstructorRun {
        scope,
        passed: None,
        message,
    };
    for statement in &constructor.body.as_ref()?.statements {
        run.statement(statement, false)?;
    }
    Some(Step::Base {
        class,
        arguments: run.passed?,
        message: run.message,
    })
}

fn key_is_message(key: &PropertyKey<'_>) -> bool {
    matches!(key, PropertyKey::StaticIdentifier(id) if id.name == "message")
        || matches!(key, PropertyKey::StringLiteral(text) if text.value == "message")
}

/// Also `true` for a key computed at run time.
fn key_may_be_message(key: &PropertyKey<'_>) -> bool {
    key_is_message(key)
        || !matches!(
            key,
            PropertyKey::StaticIdentifier(_)
                | PropertyKey::PrivateIdentifier(_)
                | PropertyKey::StringLiteral(_)
        )
}

/// Binds the plain parameters of a constructor and returns the value of a
/// parameter property `message` (`constructor(public message: string)`).
fn bind_parameters(
    params: &FormalParameters<'_>,
    arguments: &[Value],
    scope: &mut BTreeMap<String, Value>,
) -> Option<Option<Value>> {
    if params.rest.is_some() {
        return None;
    }
    let mut property = None;
    for (index, param) in params.items.iter().enumerate() {
        let BindingPattern::BindingIdentifier(id) = &param.pattern else {
            return None;
        };
        if !param.decorators.is_empty() || !param.initializer.as_deref().is_none_or(stores_only) {
            return None;
        }
        let passed = arguments.get(index).cloned().unwrap_or(Value::Missing);
        let value = match (&param.initializer, passed) {
            (Some(default), Value::Missing) => value_of(default, scope),
            // `undefined` may stand behind a value that is not read.
            (_, passed) => passed,
        };
        if id.name == "message" && (param.accessibility.is_some() || param.readonly) {
            property = Some(value.clone());
        }
        scope.insert(id.name.to_string(), value);
    }
    Some(property)
}

/// One pass over a constructor that only hands values on and stores them.
struct ConstructorRun {
    scope: BTreeMap<String, Value>,
    /// The arguments of `super(..)`, once it ran.
    passed: Option<Vec<Value>>,
    message: Option<String>,
}

impl ConstructorRun {
    /// `maybe` is set for a statement that may not run.
    fn statement(&mut self, statement: &Statement<'_>, maybe: bool) -> Option<()> {
        match statement {
            Statement::EmptyStatement(_) => Some(()),
            Statement::VariableDeclaration(declaration)
                if !maybe && declaration.kind == VariableDeclarationKind::Const =>
            {
                for declarator in &declaration.declarations {
                    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                        return None;
                    };
                    let init = declarator.init.as_ref().filter(|init| stores_only(init))?;
                    let value = value_of(init, &self.scope);
                    self.scope.insert(id.name.to_string(), value);
                }
                Some(())
            }
            // `if (Error.captureStackTrace) { .. }`: whichever way it goes,
            // the message stays.
            Statement::IfStatement(branch) if stores_only(&branch.test) => {
                self.statement(&branch.consequent, true)?;
                branch
                    .alternate
                    .as_ref()
                    .map_or(Some(()), |other| self.statement(other, true))
            }
            Statement::BlockStatement(block) if maybe => block
                .body
                .iter()
                .try_for_each(|inner| self.statement(inner, true)),
            Statement::ExpressionStatement(statement) => {
                self.expression(statement.expression.get_inner_expression(), maybe)
            }
            _ => None,
        }
    }

    fn expression(&mut self, expression: &Expression<'_>, maybe: bool) -> Option<()> {
        match expression {
            Expression::CallExpression(call) if matches!(call.callee, Expression::Super(_)) => {
                if maybe || self.passed.is_some() {
                    return None;
                }
                self.passed = Some(values(&call.arguments, &self.scope, true)?);
                Some(())
            }
            // These two set the prototype and `stack`.
            Expression::CallExpression(call) => (is_stack_or_prototype_call(call)
                && call
                    .arguments
                    .iter()
                    .all(|argument| argument.as_expression().is_some_and(stores_only)))
            .then_some(()),
            Expression::ChainExpression(chain) => match &chain.expression {
                oxc_ast::ast::ChainElement::CallExpression(call)
                    if is_stack_or_prototype_call(call)
                        && call
                            .arguments
                            .iter()
                            .all(|argument| argument.as_expression().is_some_and(stores_only)) =>
                {
                    Some(())
                }
                _ => None,
            },
            Expression::AssignmentExpression(assignment)
                if assignment.operator == oxc_ast::ast::AssignmentOperator::Assign
                    && stores_only(&assignment.right) =>
            {
                let AssignmentTarget::StaticMemberExpression(member) = &assignment.left else {
                    return None;
                };
                if !matches!(member.object, Expression::ThisExpression(_)) {
                    return None;
                }
                if member.property.name == "message" {
                    let Value::Text(text) = value_of(&assignment.right, &self.scope) else {
                        return None;
                    };
                    if maybe {
                        return None;
                    }
                    self.message = Some(text);
                }
                Some(())
            }
            _ => None,
        }
    }
}

fn is_stack_or_prototype_call(call: &CallExpression<'_>) -> bool {
    matches!(&call.callee, Expression::StaticMemberExpression(callee)
        if matches!(&callee.object, Expression::Identifier(object)
            if matches!((object.name.as_str(), callee.property.name.as_str()),
                ("Error", "captureStackTrace") | ("Object", "setPrototypeOf"))))
}

/// Whether evaluating `expression` runs no code of the project.
pub(in super::super) fn stores_only(expression: &Expression<'_>) -> bool {
    match expression.get_inner_expression() {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_)
        | Expression::Identifier(_)
        | Expression::ThisExpression(_)
        | Expression::MetaProperty(_) => true,
        // `new.target.prototype`, `NotFoundError.prototype`, `Status.Gone`.
        Expression::StaticMemberExpression(member) => {
            matches!(
                &member.object,
                Expression::Identifier(_)
                    | Expression::MetaProperty(_)
                    | Expression::ThisExpression(_)
                    | Expression::StaticMemberExpression(_)
            ) && stores_only(&member.object)
        }
        Expression::TemplateLiteral(template) => template.expressions.iter().all(stores_only),
        Expression::UnaryExpression(unary) => stores_only(&unary.argument),
        Expression::BinaryExpression(binary) => {
            stores_only(&binary.left) && stores_only(&binary.right)
        }
        Expression::LogicalExpression(logical) => {
            stores_only(&logical.left) && stores_only(&logical.right)
        }
        Expression::ConditionalExpression(choice) => {
            stores_only(&choice.test)
                && stores_only(&choice.consequent)
                && stores_only(&choice.alternate)
        }
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed && !property.method && stores_only(&property.value))
        }),
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .all(|element| element.as_expression().is_some_and(stores_only)),
        Expression::NewExpression(new) => {
            new.arguments.is_empty()
                && matches!(&new.callee, Expression::Identifier(class) if matches!(class.name.as_str(), "Date" | "Map" | "Set"))
        }
        _ => false,
    }
}

/// The values of a call's arguments. `None` for a spread, and with
/// `plain_only` for an argument that runs code and may throw first.
fn values(
    arguments: &[Argument<'_>],
    scope: &BTreeMap<String, Value>,
    plain_only: bool,
) -> Option<Vec<Value>> {
    arguments
        .iter()
        .map(|argument| {
            let expression = argument.as_expression()?;
            let value = value_of(expression, scope);
            (!plain_only || matches!(value, Value::Text(_)) || stores_only(expression))
                .then_some(value)
        })
        .collect()
}

fn value_of(expression: &Expression<'_>, scope: &BTreeMap<String, Value>) -> Value {
    match expression.get_inner_expression() {
        Expression::StringLiteral(text) => Value::Text(text.value.to_string()),
        Expression::TemplateLiteral(template) => {
            let mut text = String::new();
            for (index, quasi) in template.quasis.iter().enumerate() {
                let Some(cooked) = &quasi.value.cooked else {
                    return Value::Unknown;
                };
                text.push_str(cooked);
                if let Some(hole) = template.expressions.get(index) {
                    let Value::Text(value) = value_of(hole, scope) else {
                        return Value::Unknown;
                    };
                    text.push_str(&value);
                }
            }
            Value::Text(text)
        }
        Expression::Identifier(id) if id.name == "undefined" => Value::Missing,
        Expression::Identifier(id) => scope
            .get(id.name.as_str())
            .cloned()
            .unwrap_or(Value::Unknown),
        Expression::BinaryExpression(sum) if sum.operator == BinaryOperator::Addition => {
            match (value_of(&sum.left, scope), value_of(&sum.right, scope)) {
                (Value::Text(left), Value::Text(right)) => Value::Text(left + &right),
                _ => Value::Unknown,
            }
        }
        Expression::LogicalExpression(choice) => {
            let left = value_of(&choice.left, scope);
            let absent = match (&left, choice.operator) {
                (Value::Unknown, _) | (_, LogicalOperator::And) => return Value::Unknown,
                (Value::Missing, _) => true,
                (Value::Text(text), LogicalOperator::Or) => text.is_empty(),
                (Value::Text(_), LogicalOperator::Coalesce) => false,
            };
            if absent {
                value_of(&choice.right, scope)
            } else {
                left
            }
        }
        Expression::CallExpression(call) if call.arguments.is_empty() && !call.optional => {
            let Expression::StaticMemberExpression(callee) = &call.callee else {
                return Value::Unknown;
            };
            match (
                value_of(&callee.object, scope),
                callee.property.name.as_str(),
            ) {
                (Value::Text(text), "toLowerCase") if text.is_ascii() => {
                    Value::Text(text.to_ascii_lowercase())
                }
                (Value::Text(text), "toUpperCase") if text.is_ascii() => {
                    Value::Text(text.to_ascii_uppercase())
                }
                (Value::Text(text), "trim") if text.is_ascii() => {
                    Value::Text(text.trim().to_string())
                }
                _ => Value::Unknown,
            }
        }
        _ => Value::Unknown,
    }
}

#[cfg(test)]
mod tests;
