//! Bounded node-tap callback assertion authority (#9187).
//!
//! Registration alone does not establish that a matcher can fail the test:
//! tap requires completion, permits skipped assertions, and has a different
//! method vocabulary from AVA. Keep that profile separate from generic t.*.

use super::*;
use oxc_ast_visit::{Visit, walk};

/// Only a direct call of the public `.test` method registers a test.
pub(super) fn test_member_receiver<'a>(
    call: &'a oxc_ast::ast::CallExpression<'_>,
) -> Option<&'a str> {
    let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() else {
        return None;
    };
    let Expression::Identifier(id) = member.object.get_inner_expression() else {
        return None;
    };
    (!call.optional && !member.optional && member.property.name == "test")
        .then_some(id.name.as_str())
}

/// A default import exposes a mutable object. Withhold registration if either
/// import of the shared runner escapes or is used to replace the method.
pub(super) fn esm_test_receivers(
    program: &oxc_ast::ast::Program<'_>,
    esm_imports: &[TypeScriptImport],
    imports: &[TypeScriptImport],
) -> std::collections::BTreeSet<String> {
    let mut names: std::collections::BTreeSet<_> = esm_imports
        .iter()
        .filter(|import| {
            import.source == "tap"
                && (import.namespace || import.imported.as_deref() == Some("default"))
        })
        .map(|import| import.local.clone())
        .collect();
    if names.is_empty() {
        return names;
    }
    struct Uses<'n> {
        names: &'n std::collections::BTreeSet<String>,
        opaque: bool,
        registrations: usize,
        callbacks_confined: bool,
    }
    impl<'a> Visit<'a> for Uses<'_> {
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if test_member_receiver(call).is_some_and(|name| self.names.contains(name)) {
                self.registrations += 1;
                self.callbacks_confined &= call.arguments.last().is_some_and(|callback| {
                    inspect_callback(callback).is_some_and(|(_, calls, _)| calls.confined())
                });
                // Only the receiver is accounted for. Arguments, including the
                // callback, may still escape or overwrite the same object.
                for argument in &call.arguments {
                    self.visit_argument(argument);
                }
                return;
            }
            self.opaque |= matches!(call.callee.get_inner_expression(), Expression::Identifier(id)
                if id.name == "require")
                && matches!(call.arguments.first(), Some(Argument::StringLiteral(s)) if s.value == "tap" || s.value.starts_with("tap/"));
            walk::walk_call_expression(self, call);
        }
        fn visit_import_expression(&mut self, import: &oxc_ast::ast::ImportExpression<'a>) {
            self.opaque |= matches!(import.source.get_inner_expression(), Expression::StringLiteral(s) if s.value == "tap" || s.value.starts_with("tap/"));
            walk::walk_import_expression(self, import);
        }
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            self.opaque |= id.name == "eval" || self.names.contains(id.name.as_str());
        }
        fn visit_with_statement(&mut self, _: &oxc_ast::ast::WithStatement<'a>) {
            self.opaque = true;
        }
    }
    let mut uses = Uses {
        names: &names,
        opaque: false,
        registrations: 0,
        callbacks_confined: true,
    };
    uses.visit_program(program);
    let other_tap_import = program.body.iter().any(|statement| {
        matches!(statement,
        Statement::ImportDeclaration(import) if import.source.value.starts_with("tap/"))
    }) || esm_imports.iter().any(|import| {
        import.source == "tap" && !import.namespace && import.imported.as_deref() != Some("default")
    });
    // A subtest can reach the runner through its parent, and another import
    // can expose the same singleton. Emitted CommonJS namespace imports can
    // also read the mutable runner. Keep this proof valid across module modes.
    if uses.opaque
        || other_tap_import
        || (uses.registrations > 1 && !uses.callbacks_confined)
        || super::tests_extract::extract_mocks_from_statements(
            &program.body,
            imports,
            "",
            Path::new("tap.test.js"),
        )
        .iter()
        .any(|mock| {
            let specifier = mock.specifier();
            specifier == "tap"
                || specifier.starts_with("tap/")
                || specifier == UNRESOLVED_MOCK_SPECIFIER
        })
    {
        names.clear();
    }
    names
}

/// Tap interprets objects in any of its three argument slots as options.
/// A computed title must therefore have an independently established string
/// identity. Keep only top-level const literals with a unique binding in the
/// entire file; nested shadows deliberately refuse this bounded proof.
#[derive(Clone, Default)]
pub(super) struct RegistrationArguments {
    strings: Vec<(String, u32)>,
}

impl RegistrationArguments {
    pub(super) fn of_program(program: &oxc_ast::ast::Program<'_>) -> Self {
        #[derive(Default)]
        struct Bindings {
            names: std::collections::BTreeMap<String, usize>,
            opaque: bool,
        }
        impl<'a> Visit<'a> for Bindings {
            fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
                *self.names.entry(id.name.to_string()).or_default() += 1;
            }
            fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
                self.opaque |= id.name == "eval";
            }
            fn visit_with_statement(&mut self, _: &oxc_ast::ast::WithStatement<'a>) {
                self.opaque = true;
            }
        }
        let mut bindings = Bindings::default();
        bindings.visit_program(program);
        let mut result = Self::default();
        if bindings.opaque {
            return result;
        }
        for statement in &program.body {
            let Statement::VariableDeclaration(declaration) = statement else {
                continue;
            };
            if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
                || declaration.declare
            {
                continue;
            }
            for declarator in &declaration.declarations {
                let oxc_ast::ast::BindingPattern::BindingIdentifier(id) = &declarator.id else {
                    continue;
                };
                if bindings.names.get(id.name.as_str()) != Some(&1) {
                    continue;
                }
                if declarator.init.as_ref().is_some_and(|value| {
                    match value.get_inner_expression() {
                        Expression::StringLiteral(_) => true,
                        Expression::TemplateLiteral(template) => template.single_quasi().is_some(),
                        _ => false,
                    }
                }) {
                    result
                        .strings
                        .push((id.name.to_string(), declaration.span.end));
                }
            }
        }
        result
    }

    pub(super) fn admits(&self, call: &oxc_ast::ast::CallExpression<'_>) -> bool {
        call.arguments
            .iter()
            .filter(|arg| {
                matches!(
                    arg,
                    Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
                )
            })
            .count()
            == 1
            && call.arguments.len() <= 3
            && call.arguments.iter().all(|argument| match argument {
                Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_) => true,
                // Existing declaration-option admission checks literal skip/todo
                // properties; aliases must never inherit that literal exemption.
                Argument::StringLiteral(_) | Argument::NumericLiteral(_) => true,
                Argument::ObjectExpression(object) => object.properties.iter().all(|property| {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return false;
                    };
                    let key = match &property.key {
                        PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                        PropertyKey::StringLiteral(value) => value.value.as_str(),
                        _ => return false,
                    };
                    !property.computed
                        && !property.method
                        && property.kind == oxc_ast::ast::PropertyKind::Init
                        && key != "__proto__"
                        && matches!(
                            property.value.get_inner_expression(),
                            Expression::StringLiteral(_)
                                | Expression::BooleanLiteral(_)
                                | Expression::NumericLiteral(_)
                                | Expression::NullLiteral(_)
                        )
                }),
                Argument::TemplateLiteral(template) => template.single_quasi().is_some(),
                Argument::Identifier(id) => self
                    .strings
                    .iter()
                    .any(|(name, end)| name == id.name.as_str() && *end <= call.span.start),
                _ => false,
            })
    }
}

/// Inline callbacks with an untouched context, bounded equality or throw checks,
/// and either a returned async lifetime or one final synchronous `t.end()`.
/// Everything else keeps its test relation but receives no oracle credit.
pub(super) fn callback_has_assertion_authority(
    callback: &Argument<'_>,
    receiver: Option<&str>,
    source: &SourceText<'_>,
) -> bool {
    let Some((statements, calls, asynchronous)) = inspect_callback(callback) else {
        return false;
    };
    if receiver != Some(calls.receiver) || !calls.confined() || !calls.supported {
        return false;
    }
    let (Some(first), Some(last)) = (statements.first(), statements.last()) else {
        return false;
    };
    let Some(text) = source.get(first.span().start as usize..last.span().end as usize) else {
        return false;
    };
    let masked = super::tests_extract::mask_comments_and_strings_text(text);
    if super::tests_extract::file_is_opaque(&masked) {
        return false;
    }
    if calls.ends == 0 {
        return asynchronous;
    }
    calls.ends == 1
        && matches!(last, Statement::ExpressionStatement(statement)
            if matches!(statement.expression.get_inner_expression(), Expression::CallExpression(call)
                if is_context_end(call, calls.receiver)))
}

fn inspect_callback<'b, 'a>(
    callback: &'b Argument<'a>,
) -> Option<(&'b [Statement<'a>], ContextCalls<'b>, bool)> {
    let (params, statements, asynchronous) = match callback {
        Argument::ArrowFunctionExpression(arrow) => {
            (&arrow.params, &arrow.body.statements, arrow.r#async)
        }
        Argument::FunctionExpression(function) if !function.generator => {
            let body = function.body.as_ref()?;
            (&function.params, &body.statements, function.r#async)
        }
        _ => return None,
    };
    // Parameter initializers and destructuring patterns execute before the
    // body and can replace the matcher, leak the context or call eval without
    // the body visitor ever seeing it. Only plain identifier parameters
    // without defaults or a rest element are inspectable; refuse the rest.
    if params.rest.is_some()
        || params.items.iter().any(|param| {
            param.initializer.is_some()
                || !matches!(
                    param.pattern,
                    oxc_ast::ast::BindingPattern::BindingIdentifier(_)
                )
        })
    {
        return None;
    }
    let oxc_ast::ast::BindingPattern::BindingIdentifier(receiver) = &params.items.first()?.pattern
    else {
        return None;
    };
    let mut calls = ContextCalls {
        receiver: receiver.name.as_str(),
        uses: 0,
        count: 0,
        ends: 0,
        supported: true,
        may_escape: false,
    };
    for statement in statements {
        calls.visit_statement(statement);
    }
    Some((statements, calls, asynchronous))
}

struct ContextCalls<'s> {
    receiver: &'s str,
    uses: usize,
    count: usize,
    ends: usize,
    supported: bool,
    may_escape: bool,
}

impl ContextCalls<'_> {
    fn confined(&self) -> bool {
        !self.may_escape && self.uses == self.count
    }
}

impl<'a> Visit<'a> for ContextCalls<'_> {
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        self.uses += usize::from(id.name == self.receiver);
        // Direct eval can replace a lexical context's matcher without an
        // AST reference to that context, even inside template interpolation.
        self.may_escape |= matches!(id.name.as_str(), "eval" | "arguments");
    }

    fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
        self.may_escape = true;
    }

    fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.uses += usize::from(id.name == self.receiver);
    }

    fn visit_with_statement(&mut self, _statement: &oxc_ast::ast::WithStatement<'a>) {
        // A with object can replace what the callback's receiver resolves to.
        self.may_escape = true;
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
            && matches!(member.object.get_inner_expression(), Expression::Identifier(id)
                if id.name == self.receiver)
        {
            self.count += 1;
            let method = member.property.name.as_str();
            self.may_escape |=
                !matches!(method, "equal" | "strictEqual" | "same" | "throws" | "end");
            if method == "end" {
                self.ends += 1;
            }
            self.supported &= !call.optional
                && !member.optional
                && match method {
                    "equal" | "strictEqual" | "same" => {
                        call.arguments.len() == 2
                            && call
                                .arguments
                                .iter()
                                .all(|arg| !matches!(arg, Argument::SpreadElement(_)))
                    }
                    // Bare throws checks that a synchronous function throws.
                    // Other arguments can be filters, messages or skip options.
                    "throws" => matches!(call.arguments.as_slice(),
                        [thrower] if super::oracle::inline_thrower_matches(thrower, false)),
                    "end" => call.arguments.is_empty(),
                    _ => false,
                };
        }
        walk::walk_call_expression(self, call);
    }
}

fn is_context_end(call: &oxc_ast::ast::CallExpression<'_>, receiver: &str) -> bool {
    call.arguments.is_empty()
        && matches!(call.callee.get_inner_expression(), Expression::StaticMemberExpression(member)
            if member.property.name == "end"
                && matches!(member.object.get_inner_expression(), Expression::Identifier(id)
                    if id.name == receiver))
}
