//! Import-resolved Effect test execution and assertion boundaries.
//!
//! A returned Effect runs only under the Effect adapter or an awaited runner.
//! Callbacks inside a merely constructed program donate no assertions. The
//! semantic interpreter separately proves that an assertion observes a change.

use super::vitest_reexport::EFFECT_ADAPTER;
use super::*;

/// Binding identifiers are declarations, not escapes of a runner value.
/// In particular `layer(...)(it => ...)` may reuse the imported spelling.
pub(super) fn registration_use_code(statements: &[Statement<'_>], source: &str) -> Option<String> {
    use oxc_ast_visit::Visit;
    #[derive(Default)]
    struct Bindings(Vec<std::ops::Range<usize>>);
    impl<'a> Visit<'a> for Bindings {
        fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.0
                .push(identifier.span.start as usize..identifier.span.end as usize);
        }
    }
    let mut bindings = Bindings::default();
    for statement in statements {
        bindings.visit_statement(statement);
    }
    super::tests_extract::byte_preserving_code_mask(&super::tests_extract::blank_ranges(
        source,
        &bindings.0,
    ))
    .filter(|code| !super::tests_extract::file_is_opaque(code))
}

/// Effect's module object may be read through its members, including a
/// combinator passed directly to `pipe`. Passing the module itself or writing
/// one of its members withdraws its API identity.
pub(super) fn api_root_is_read_only(
    code: &str,
    import: &TypeScriptImport,
    declaration: oxc_span::Span,
) -> bool {
    if super::tests_extract::identifier_written_strictly(code, &import.local) {
        return false;
    }
    let module_root = (import.source == "effect"
        && matches!(import.imported.as_deref(), Some("Effect" | "Layer")))
        || import.namespace;
    if !module_root {
        return true;
    }
    let minimum_members = usize::from(import.source == "effect" && import.namespace) + 1;
    super::tests_extract::identifier_occurrences(code, &import.local)
        .filter(|offset| {
            *offset < declaration.start as usize || *offset >= declaration.end as usize
        })
        .all(|offset| {
            let before = code[..offset].trim_end();
            if before.ends_with("delete") || before.ends_with("++") || before.ends_with("--") {
                return false;
            }
            let mut rest = &code[offset + import.local.len()..];
            let mut members = 0;
            while let Some(after_dot) = rest.trim_start().strip_prefix('.') {
                let after_dot = after_dot.trim_start();
                let length = after_dot
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || matches!(*c, '_' | '$'))
                    .count();
                if length == 0 {
                    return false;
                }
                members += 1;
                rest = &after_dot[length..];
            }
            let tail = rest.trim_start();
            members >= minimum_members
                && !tail.starts_with('[')
                && !tail.starts_with("++")
                && !tail.starts_with("--")
                && !super::tests_extract::identifier_written_strictly(
                    &format!("member {}", tail.chars().take(5).collect::<String>()),
                    "member",
                )
        })
}

/// A supported enhanced registration. Ordinary `it` and `test` deliberately
/// remain with the Vitest registration reader.
pub(super) fn registration<'s>(
    call: &'s oxc_ast::ast::CallExpression<'_>,
    imports: &[TypeScriptImport],
) -> Option<(&'s str, TypeScriptEffectTestExecution)> {
    let callee = factory_base(call)?;
    let (root, members) = chain(callee)?;
    let import = imports
        .iter()
        .find(|import| import.local == root && import.source == EFFECT_ADAPTER)?;
    let members = if import.namespace {
        match members.as_slice() {
            ["it", rest @ ..] => rest,
            rest => rest,
        }
    } else {
        match import.imported.as_deref()? {
            "it" => members.as_slice(),
            "effect" | "live" | "scoped" | "scopedLive" => {
                return registration_mode(call, import.imported.as_deref()?, &members)
                    .map(|mode| (root, mode));
            }
            _ => return None,
        }
    };
    let (name, modifiers) = members.split_first()?;
    registration_mode(call, name, modifiers).map(|mode| (root, mode))
}

fn registration_mode(
    call: &oxc_ast::ast::CallExpression<'_>,
    name: &str,
    modifiers: &[&str],
) -> Option<TypeScriptEffectTestExecution> {
    let execution = method(name)?;
    // Property generation and expected-failure inversion both run callbacks,
    // but neither has a bounded value/verdict interpretation here. Retain
    // their real registration and callback without donating any assertions.
    if matches!(modifiers, ["prop"] | ["fails"]) {
        return unresolved_callback(call).map(|_| TypeScriptEffectTestExecution::Unresolved);
    }
    // The enhanced tester has no concurrent/sequential/todo API. Dynamic
    // skip factories and table expansion require their own concrete witness.
    if !modifiers.is_empty() && modifiers != ["only"] {
        return None;
    }
    Some(execution)
}

/// The callback of a genuine unresolved registration, including an ordinary
/// callback behind an unproved layer setup. A property schema is not a callback.
pub(super) fn unresolved_callback<'s, 'a>(
    call: &'s oxc_ast::ast::CallExpression<'a>,
) -> Option<&'s Argument<'a>> {
    let (_, members) = chain(factory_base(call)?)?;
    let index = if members.last().copied() == Some("prop") {
        2
    } else {
        1
    };
    let callback = call.arguments.get(index)?;
    callback_body(callback, None).map(|_| callback)
}

/// The enhanced `.each` takes one whole case, not Vitest's tuple spreading.
/// Its nonempty literal table proves registration; row-sensitive activation
/// still needs its own concrete input witness in the semantic interpreter.
pub(super) fn is_each(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    matches!(call.callee.get_inner_expression(), Expression::CallExpression(factory)
        if matches!(factory.callee.get_inner_expression(), Expression::StaticMemberExpression(member)
            if member.property.name == "each"))
}

pub(super) fn uses_live_method(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    factory_base(call)
        .and_then(chain)
        .is_some_and(|(_, members)| {
            members
                .iter()
                .any(|name| matches!(*name, "live" | "scopedLive"))
        })
}

pub(super) fn context_parameter(
    call: &oxc_ast::ast::CallExpression<'_>,
    callback: &Argument<'_>,
) -> Option<String> {
    let (_, _, parameters, _) = callback_body(callback, None)?;
    let index = usize::from(is_each(call));
    super::owners::binding_identifier_name(&parameters.items.get(index)?.pattern)
        .map(str::to_string)
}

fn factory_base<'s, 'a>(call: &'s oxc_ast::ast::CallExpression<'a>) -> Option<&'s Expression<'a>> {
    let Expression::CallExpression(factory) = call.callee.get_inner_expression() else {
        return Some(&call.callee);
    };
    let Expression::StaticMemberExpression(member) = factory.callee.get_inner_expression() else {
        return None;
    };
    if member.optional || factory.arguments.len() != 1 {
        return None;
    }
    let active = match (member.property.name.as_str(), factory.arguments.first()?) {
        ("each", Argument::ArrayExpression(array)) => {
            !array.elements.is_empty()
                && array.elements.len() <= 64
                && array
                    .elements
                    .iter()
                    .all(|element| element.as_expression().is_some())
        }
        ("skipIf", Argument::BooleanLiteral(condition)) => !condition.value,
        ("runIf", Argument::BooleanLiteral(condition)) => condition.value,
        _ => false,
    };
    active.then_some(&member.object)
}

pub(super) struct LayerBody<'s, 'a> {
    pub(super) root: &'s str,
    pub(super) title: Option<&'s Argument<'a>>,
    pub(super) local: &'s str,
    pub(super) statements: &'s oxc_allocator::Vec<'a, Statement<'a>>,
    /// The actual imported Layer module supplying an exact `Layer.empty`.
    /// The declaration scope must still reject a shadowed import spelling.
    pub(super) empty_layer_root: Option<&'s str>,
}

/// A layer suite supplies its callback with an enhanced test object. Merely
/// naming a parameter `it` gives no such authority.
pub(super) fn layer_body<'s, 'a>(
    call: &'s oxc_ast::ast::CallExpression<'a>,
    imports: &[TypeScriptImport],
) -> Option<LayerBody<'s, 'a>> {
    let Expression::CallExpression(factory) = call.callee.get_inner_expression() else {
        return None;
    };
    let (root, members) = chain(&factory.callee)?;
    let import = imports
        .iter()
        .find(|import| import.local == root && import.source == EFFECT_ADAPTER)?;
    let valid = if import.namespace {
        members.as_slice() == ["layer"] || members.as_slice() == ["it", "layer"]
    } else {
        match import.imported.as_deref() {
            Some("layer") => members.is_empty(),
            Some("it") => members.as_slice() == ["layer"],
            _ => false,
        }
    };
    if !valid {
        return None;
    }
    let (title, callback) = match call.arguments.as_slice() {
        [callback] => (None, callback),
        [title, callback] => (Some(title), callback),
        _ => return None,
    };
    let (statements, expression, parameters, generator) = callback_body(callback, None)?;
    if expression || generator || parameters.rest.is_some() || parameters.items.len() != 1 {
        return None;
    }
    let local = super::owners::binding_identifier_name(&parameters.items.first()?.pattern)?;
    let empty_layer_root = (!factory.optional && !call.optional && factory.arguments.len() == 1)
        .then(|| empty_layer_root(factory.arguments.first()?, imports))
        .flatten();
    Some(LayerBody {
        root,
        title,
        local,
        statements,
        empty_layer_root,
    })
}

fn empty_layer_root<'s>(
    provider: &'s Argument<'_>,
    imports: &[TypeScriptImport],
) -> Option<&'s str> {
    let (root, members) = chain(provider.as_expression()?)?;
    let import = imports.iter().find(|import| import.local == root)?;
    let empty = match (import.source.as_str(), import.namespace) {
        ("effect", true) => members.as_slice() == ["Layer", "empty"],
        ("effect", false) => {
            import.imported.as_deref() == Some("Layer") && members.as_slice() == ["empty"]
        }
        ("effect/Layer", true) => members.as_slice() == ["empty"],
        _ => false,
    };
    empty.then_some(root)
}

/// An active-looking enhanced registration outside the bounded profile
/// must be disclosed as partial extraction rather than absence of tests.
pub(super) fn unextracted_registration(
    call: &oxc_ast::ast::CallExpression<'_>,
    imports: &[TypeScriptImport],
) -> bool {
    let callee = match call.callee.get_inner_expression() {
        Expression::CallExpression(factory) => {
            if let Expression::StaticMemberExpression(member) =
                factory.callee.get_inner_expression()
                && match (member.property.name.as_str(), factory.arguments.first()) {
                    ("each", Some(Argument::ArrayExpression(array))) => array.elements.is_empty(),
                    ("skipIf", Some(Argument::BooleanLiteral(condition))) => condition.value,
                    ("runIf", Some(Argument::BooleanLiteral(condition))) => !condition.value,
                    _ => false,
                }
            {
                return false;
            }
            &factory.callee
        }
        callee => callee,
    };
    let Some((root, members)) = chain(callee) else {
        return false;
    };
    let Some(import) = imports
        .iter()
        .find(|import| import.local == root && import.source == EFFECT_ADAPTER)
    else {
        return false;
    };
    if members
        .iter()
        .any(|member| matches!(*member, "skip" | "todo"))
    {
        return false;
    }
    if import.namespace {
        return members.iter().any(|member| method(member).is_some());
    }
    match import.imported.as_deref() {
        Some("it" | "test") => members
            .first()
            .is_some_and(|member| method(member).is_some()),
        Some(name) if method(name).is_some() => true,
        _ => false,
    }
}

fn method(name: &str) -> Option<TypeScriptEffectTestExecution> {
    match name {
        "effect" | "live" => Some(TypeScriptEffectTestExecution::Effect),
        "scoped" | "scopedLive" => Some(TypeScriptEffectTestExecution::LegacyScoped),
        _ => None,
    }
}

fn chain<'s>(expression: &'s Expression<'_>) -> Option<(&'s str, Vec<&'s str>)> {
    match expression.get_inner_expression() {
        Expression::Identifier(identifier) => Some((identifier.name.as_str(), Vec::new())),
        Expression::StaticMemberExpression(member) if !member.optional => {
            let (root, mut members) = chain(&member.object)?;
            members.push(member.property.name.as_str());
            Some((root, members))
        }
        _ => None,
    }
}

type Body<'s, 'a> = (
    &'s oxc_allocator::Vec<'a, Statement<'a>>,
    bool,
    &'s FormalParameters<'a>,
    bool,
);

fn callback_body<'s, 'a>(
    callback: &'s Argument<'a>,
    referenced: Option<&'s Function<'a>>,
) -> Option<Body<'s, 'a>> {
    if let Some(function) = referenced {
        return Some((
            &function.body.as_ref()?.statements,
            false,
            &function.params,
            function.generator,
        ));
    }
    match callback {
        Argument::ArrowFunctionExpression(arrow) => Some((
            &arrow.body.statements,
            arrow.expression,
            &arrow.params,
            false,
        )),
        Argument::FunctionExpression(function) => Some((
            &function.body.as_ref()?.statements,
            false,
            &function.params,
            function.generator,
        )),
        _ => None,
    }
}
