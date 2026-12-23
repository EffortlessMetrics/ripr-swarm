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
//! - the module is a `const` of the same hook whose initializer is exactly
//!   `await Test.createTestingModule({...}).compile()`: any call between the
//!   two (`overrideProvider`, `overrideGuard`, `useMocker`) refuses the module;
//! - the class is a bare entry of the module's own `providers` or
//!   `controllers` array; a spread entry refuses the module, and a
//!   `{ provide: X, ... }` entry refuses `X` (`useValue`, `useClass` and
//!   `useFactory` hand back another object);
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

use super::*;

/// One compiled testing module a hook declares: its local name and the
/// classes it provides as written.
pub(super) struct TestingModule {
    local: String,
    classes: Vec<String>,
}

/// `true` when the file imports from `@nestjs/testing`.
pub(super) fn imports_nest_testing(source: &str) -> bool {
    source.contains("'@nestjs/testing'") || source.contains("\"@nestjs/testing\"")
}

/// The compiled testing modules `statements` declare with `const`.
pub(super) fn testing_modules(statements: &[Statement<'_>]) -> Vec<TestingModule> {
    let mut modules = Vec::new();
    for statement in statements {
        let Statement::VariableDeclaration(declaration) = statement else {
            continue;
        };
        if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const {
            continue;
        }
        for declarator in &declaration.declarations {
            if let BindingPattern::BindingIdentifier(identifier) = &declarator.id
                && let Some(init) = &declarator.init
                && let Some(classes) = compiled_module_classes(init)
            {
                modules.push(TestingModule {
                    local: identifier.name.to_string(),
                    classes,
                });
            }
        }
    }
    modules
}

/// The classes `await Test.createTestingModule({...}).compile()` provides
/// as written, or `None` for any other expression.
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
    let Expression::CallExpression(create) = compile_member.object.without_parentheses() else {
        return None;
    };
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
    let mut replaced = Vec::new();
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
                        // A quoted, computed or shorthand key can name the
                        // token too, so anything but a plain key refuses.
                        if field.computed || field.shorthand {
                            return None;
                        }
                        let is_provide = match &field.key {
                            PropertyKey::StaticIdentifier(key) => key.name == "provide",
                            PropertyKey::StringLiteral(key) => key.value == "provide",
                            _ => return None,
                        };
                        if is_provide {
                            let Expression::Identifier(token) = &field.value else {
                                return None;
                            };
                            replaced.push(token.name.to_string());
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

/// The class `expression` resolves from one of `modules`:
/// `<module>.get(X)`, optionally awaited, or `await <module>.resolve(X)`.
/// Nest's `resolve` returns a Promise, so an unawaited `resolve` refuses.
pub(super) fn resolved_class(
    expression: &Expression<'_>,
    modules: &[TestingModule],
) -> Option<String> {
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
    modules
        .iter()
        .find(|candidate| candidate.local == module.name.as_str())
        .filter(|candidate| {
            candidate
                .classes
                .iter()
                .any(|listed| listed == class.name.as_str())
        })
        .map(|_| class.name.to_string())
}

/// Body form (#18085): the locals a test callback's own top-level
/// statements declare as `const name = <module>.get(X)` (or `await
/// <module>.resolve(X)`) from a testing module the same statements compile,
/// each paired with `X` and the byte offset of its declared name. A name the
/// callback binds anywhere else (a parameter, a `catch` binding, a nested
/// declaration) may hold another object at a call, so it is left out; the
/// caller also drops a name written anywhere but its declaration. Empty
/// unless the file imports from `@nestjs/testing`.
pub(super) fn body_receivers(
    callback: &Argument<'_>,
    statements: &[Statement<'_>],
    source: &str,
) -> Vec<(String, String, usize)> {
    let modules = testing_modules(statements);
    if modules.is_empty() || !imports_nest_testing(source) {
        return Vec::new();
    }
    let mut receivers = Vec::new();
    for statement in statements {
        let Statement::VariableDeclaration(declaration) = statement else {
            continue;
        };
        if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const {
            continue;
        }
        for declarator in &declaration.declarations {
            if let BindingPattern::BindingIdentifier(identifier) = &declarator.id
                && let Some(init) = &declarator.init
                && let Some(class) = resolved_class(init, &modules)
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
