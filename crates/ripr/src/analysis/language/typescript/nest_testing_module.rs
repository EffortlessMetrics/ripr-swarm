//! NestJS testing-module receivers (#18085).
//!
//! The idiomatic NestJS unit test builds the class under test through a
//! testing module rather than `new`:
//!
//! ```ts
//! beforeEach(async () => {
//!   const module = await Test.createTestingModule({ providers: [AppService] }).compile();
//!   service = module.get<AppService>(AppService);
//! });
//! ```
//!
//! `module.get(AppService)` returns the module's instance of `AppService`
//! itself, so a hook write of that call binds the receiver like
//! `service = new AppService()`. The reading is syntax-only and fail-closed:
//!
//! - the file imports from `@nestjs/testing`;
//! - the module is `await Test.createTestingModule({...}).compile()` in a name
//!   the same hook declares, or assigns exactly once, before the read
//!   (#22401). Between the two calls only `useMocker` and `setLogger` (they
//!   never touch a listed class) and `override...(T).useValue/useClass/
//!   useFactory(..)` are read; an override refuses `T`, any other call
//!   refuses the module;
//! - the class is a bare entry of the module's own `providers` or
//!   `controllers` array; a spread entry refuses the module, and a
//!   `{ provide: X, ... }` entry refuses `X` (`useValue`, `useClass` and
//!   `useFactory` hand back another object). A token may be a name, a string,
//!   a member (`config.KEY`) or a `get...Token(Entity)` call; any other
//!   refuses the module;
//! - the write is `<module>.get(X)` (optionally awaited) or
//!   `await <module>.resolve(X)` with exactly that one argument, with or
//!   without type arguments; `resolve` returns a Promise, so an unawaited
//!   `resolve` hands back the Promise rather than the class.
//!
//! Body form: a test callback that compiles the module itself and declares
//! `const service = module.get(AppService);` binds `service` the same way,
//! under the same rules, when the body writes `service` only at its
//! declaration and binds it nowhere else in the callback (a parameter or
//! `catch` binding of that name refuses it). Extraction records those names
//! on the test (`testing_module_receivers`) so the relation readers need no
//! reparse.
//!
//! The same readers serve Angular's `TestBed` (`angular_test_bed.rs`) and the
//! functions of the test file that build the class (`class_helpers.rs`).

use super::angular_test_bed::ModuleSetups;
use super::*;

/// A name that hands out an instance: a compiled testing module or an
/// Angular component fixture.
pub(super) struct TestingModule {
    local: String,
    /// Where the name receives its value. A read before it is refused.
    held_from: u32,
    gives: Gives,
}

enum Gives {
    /// `get(X)` and `resolve(X)` give one of these classes.
    Classes(Vec<String>),
    /// `componentInstance` is this class.
    Component(String),
}

/// The testing modules and component fixtures `statements` put in a name,
/// by declaration or by the only assignment of that name in them.
pub(super) fn testing_modules(
    statements: &[Statement<'_>],
    setups: &ModuleSetups,
) -> Vec<TestingModule> {
    if !setups.nest && !setups.angular {
        return Vec::new();
    }
    let mut modules = Vec::new();
    let mut reassignable = false;
    for statement in statements {
        match statement {
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    if let BindingPattern::BindingIdentifier(identifier) = &declarator.id
                        && let Some(init) = &declarator.init
                        && let Some(gives) = given_by(init)
                    {
                        reassignable |= !declaration.kind.is_const();
                        modules.push((
                            TestingModule {
                                local: identifier.name.to_string(),
                                held_from: init.span().end,
                                gives,
                            },
                            0,
                        ));
                    }
                }
            }
            Statement::ExpressionStatement(statement) => {
                if let Expression::AssignmentExpression(assignment) =
                    statement.expression.without_parentheses()
                    && assignment.operator == oxc_ast::ast::AssignmentOperator::Assign
                    && let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(target) =
                        &assignment.left
                    && let Some(gives) = given_by(&assignment.right)
                {
                    reassignable = true;
                    modules.push((
                        TestingModule {
                            local: target.name.to_string(),
                            held_from: assignment.span.end,
                            gives,
                        },
                        1,
                    ));
                }
            }
            _ => {}
        }
    }
    let writes = if reassignable {
        write_counts(statements)
    } else {
        std::collections::HashMap::new()
    };
    modules
        .into_iter()
        .filter(|(module, own)| {
            writes.get(module.local.as_str()).copied().unwrap_or(0) == *own
                && match module.gives {
                    Gives::Classes(_) => setups.nest,
                    Gives::Component(_) => setups.creates_components(),
                }
        })
        .map(|(module, _)| module)
        .collect()
}

fn given_by(value: &Expression<'_>) -> Option<Gives> {
    compiled_module_classes(value)
        .map(Gives::Classes)
        .or_else(|| super::angular_test_bed::created_component(value).map(Gives::Component))
}

/// How many times `statements` write each name, at any depth, declarations
/// not counted.
fn write_counts<'a>(statements: &[Statement<'a>]) -> std::collections::HashMap<&'a str, usize> {
    use oxc_ast_visit::Visit;
    #[derive(Default)]
    struct Writes<'a> {
        counts: std::collections::HashMap<&'a str, usize>,
    }
    impl<'a> Visit<'a> for Writes<'a> {
        fn visit_simple_assignment_target(
            &mut self,
            target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
        ) {
            if let Some(name) = target.get_identifier_name() {
                *self.counts.entry(name).or_default() += 1;
            }
            oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
        }
        // `({ module } = other)` writes the name through a shorthand target.
        fn visit_assignment_target_property_identifier(
            &mut self,
            target: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
        ) {
            *self.counts.entry(target.binding.name.as_str()).or_default() += 1;
            oxc_ast_visit::walk::walk_assignment_target_property_identifier(self, target);
        }
    }
    let mut writes = Writes::default();
    for statement in statements {
        writes.visit_statement(statement);
    }
    writes.counts
}

/// The classes `await Test.createTestingModule({...})<overrides>.compile()`
/// provides as written, or `None` for any other expression.
fn compiled_module_classes(init: &Expression<'_>) -> Option<Vec<String>> {
    let Expression::AwaitExpression(awaited) = init.without_parentheses() else {
        return None;
    };
    let Expression::CallExpression(compile) = awaited.argument.without_parentheses() else {
        return None;
    };
    let Expression::StaticMemberExpression(compile_member) = &compile.callee else {
        return None;
    };
    if compile.optional
        || compile_member.optional
        || compile_member.property.name != "compile"
        || !compile.arguments.is_empty()
    {
        return None;
    }
    let mut replaced = Vec::new();
    let create = builder_start(&compile_member.object, &mut replaced)?;
    let Expression::StaticMemberExpression(create_member) = &create.callee else {
        return None;
    };
    if create.optional
        || create_member.optional
        || create_member.property.name != "createTestingModule"
        || !matches!(&create_member.object, Expression::Identifier(test) if test.name == "Test")
    {
        return None;
    }
    let [Argument::ObjectExpression(metadata)] = create.arguments.as_slice() else {
        return None;
    };
    let mut classes = Vec::new();
    for property in &metadata.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        let key = match &property.key {
            PropertyKey::StaticIdentifier(key) => key.name.as_str(),
            PropertyKey::StringLiteral(key) => key.value.as_str(),
            _ => return None,
        };
        if property.computed || !matches!(key, "providers" | "controllers") {
            continue;
        }
        let Expression::ArrayExpression(entries) = &property.value else {
            return None;
        };
        for entry in &entries.elements {
            match entry {
                oxc_ast::ast::ArrayExpressionElement::Identifier(class) => {
                    classes.push(class.name.to_string());
                }
                oxc_ast::ast::ArrayExpressionElement::ObjectExpression(provider) => {
                    for field in &provider.properties {
                        let ObjectPropertyKind::ObjectProperty(field) = field else {
                            return None;
                        };
                        // A computed key can name the token too.
                        if field.computed {
                            return None;
                        }
                        let is_provide = match &field.key {
                            PropertyKey::StaticIdentifier(key) => key.name == "provide",
                            PropertyKey::StringLiteral(key) => key.value == "provide",
                            _ => return None,
                        };
                        if is_provide {
                            // `{ provide }`: the token is out of sight.
                            if field.shorthand {
                                return None;
                            }
                            token_names(&field.value, &mut replaced)?;
                        }
                    }
                }
                _ => return None,
            }
        }
    }
    classes.retain(|class| !replaced.contains(class));
    Some(classes)
}

/// The `createTestingModule` call a builder chain starts with. Each token an
/// override replaces goes to `replaced`.
fn builder_start<'b, 'a>(
    builder: &'b Expression<'a>,
    replaced: &mut Vec<String>,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
    let mut current = builder;
    loop {
        let (call, member) = member_call(current)?;
        match member.property.name.as_str() {
            "createTestingModule" => return Some(call),
            // `useMocker` answers only for a dependency no provider names.
            "useMocker" | "setLogger" => current = &member.object,
            "useValue" | "useClass" | "useFactory" => {
                let (override_call, override_member) = member_call(&member.object)?;
                if !matches!(
                    override_member.property.name.as_str(),
                    "overrideProvider"
                        | "overrideGuard"
                        | "overrideInterceptor"
                        | "overridePipe"
                        | "overrideFilter"
                ) {
                    return None;
                }
                let [token] = override_call.arguments.as_slice() else {
                    return None;
                };
                token_names(token.as_expression()?, replaced)?;
                current = &override_member.object;
            }
            _ => return None,
        }
    }
}

/// `object.name(..)`, neither link optional.
pub(super) fn member_call<'b, 'a>(
    expression: &'b Expression<'a>,
) -> Option<(
    &'b oxc_ast::ast::CallExpression<'a>,
    &'b oxc_ast::ast::StaticMemberExpression<'a>,
)> {
    let Expression::CallExpression(call) = expression.without_parentheses() else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    (!call.optional && !member.optional).then_some((&**call, &**member))
}

/// Adds the names a provider token could stand for, or refuses a token that
/// does not show them.
fn token_names(token: &Expression<'_>, names: &mut Vec<String>) -> Option<()> {
    match token {
        Expression::Identifier(name) => names.push(name.name.to_string()),
        Expression::StringLiteral(_) => {}
        Expression::StaticMemberExpression(member) => {
            names.push(member.property.name.to_string());
        }
        // `getRepositoryToken(User)`, `getModelToken(User.name)`,
        // `getQueueToken('mail')`.
        Expression::CallExpression(call) => {
            let Expression::Identifier(callee) = &call.callee else {
                return None;
            };
            if !callee.name.starts_with("get") || !callee.name.ends_with("Token") {
                return None;
            }
            for argument in &call.arguments {
                token_names(argument.as_expression()?, names)?;
            }
        }
        _ => return None,
    }
    Some(())
}

/// The class a helper of the file builds (`class_helpers.rs`), or the one
/// `expression` resolves from one of `modules`:
/// `<module>.get(X)`, optionally awaited, or `await <module>.resolve(X)`;
/// or the class an Angular `TestBed` or component fixture hands out.
/// Nest's `resolve` returns a Promise, so an unawaited `resolve` refuses.
pub(super) fn resolved_class(
    expression: &Expression<'_>,
    modules: &[TestingModule],
    setups: &ModuleSetups,
) -> Option<String> {
    if let Some(class) = super::angular_test_bed::injected_class(expression, setups)
        .or_else(|| setups.helpers.instance(expression))
    {
        return Some(class);
    }
    if let Expression::StaticMemberExpression(member) = expression.without_parentheses()
        && !member.optional
        && member.property.name == "componentInstance"
    {
        if let Expression::Identifier(fixture) = &member.object {
            return modules.iter().find_map(|module| match &module.gives {
                Gives::Component(class)
                    if module.local == fixture.name.as_str()
                        && module.held_from <= member.span.start =>
                {
                    Some(class.clone())
                }
                _ => None,
            });
        }
        return super::angular_test_bed::created_component(&member.object)
            .filter(|_| setups.creates_components());
    }
    let (expression, awaited) = match expression.without_parentheses() {
        Expression::AwaitExpression(awaited) => (awaited.argument.without_parentheses(), true),
        other => (other, false),
    };
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    if call.optional
        || member.optional
        || !match member.property.name.as_str() {
            "get" => true,
            "resolve" => awaited,
            _ => false,
        }
    {
        return None;
    }
    let Expression::Identifier(module) = &member.object else {
        return None;
    };
    let [Argument::Identifier(class)] = call.arguments.as_slice() else {
        return None;
    };
    if !setups.known_by_one_name(class.name.as_str()) {
        return None;
    }
    modules
        .iter()
        .filter(|candidate| {
            candidate.local == module.name.as_str() && candidate.held_from <= call.span.start
        })
        .any(|candidate| {
            matches!(&candidate.gives, Gives::Classes(classes)
                if classes.iter().any(|listed| listed == class.name.as_str()))
        })
        .then(|| class.name.to_string())
}

/// Body form (#18085): the locals a test callback's own top-level
/// statements declare with a value that [`resolved_class`] reads, each paired
/// with the class and the byte offset of its declared name. A name the
/// callback binds anywhere else (a parameter, a `catch` binding, a nested
/// declaration) may hold another object at a call, so it is left out; the
/// caller also drops a name written anywhere but its declaration.
pub(super) fn body_receivers(
    callback: &Argument<'_>,
    statements: &[Statement<'_>],
    setups: &ModuleSetups,
) -> Vec<(String, String, usize)> {
    let modules = testing_modules(statements, setups);
    let mut receivers = Vec::new();
    for statement in statements {
        let Statement::VariableDeclaration(declaration) = statement else {
            continue;
        };
        for declarator in &declaration.declarations {
            receivers.extend(setups.helpers.destructured(declarator));
            if let BindingPattern::BindingIdentifier(identifier) = &declarator.id
                && let Some(init) = &declarator.init
                && let Some(class) = resolved_class(init, &modules, setups)
            {
                receivers.push((
                    identifier.name.to_string(),
                    class,
                    identifier.span.start as usize,
                ));
            }
        }
    }
    if receivers.is_empty() {
        return receivers;
    }
    let bindings = binding_counts(callback);
    receivers.retain(|(name, _, _)| bindings.get(name.as_str()) == Some(&1));
    receivers
}

/// How many times each name is bound anywhere in `callback`: parameters,
/// `catch` bindings, declarations, function and class names, nested ones
/// included.
fn binding_counts<'a>(callback: &Argument<'a>) -> std::collections::HashMap<&'a str, usize> {
    use oxc_ast_visit::Visit;
    #[derive(Default)]
    struct Bindings<'a> {
        counts: std::collections::HashMap<&'a str, usize>,
    }
    impl<'a> Visit<'a> for Bindings<'a> {
        fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
            *self.counts.entry(id.name.as_str()).or_default() += 1;
        }
    }
    let mut bindings = Bindings::default();
    bindings.visit_argument(callback);
    bindings.counts
}
