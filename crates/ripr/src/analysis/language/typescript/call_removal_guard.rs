//! Counted call removal (#10157). Identity and execution order are a single
//! bounded witness; unsupported statements withhold this additional credit.

use super::*;

pub(crate) struct RemovedMethodCall {
    pub(crate) receiver: String,
    pub(crate) method: String,
    argument_names: Vec<String>,
}

/// Broad, syntax-light recognition that a call statement was replaced by a
/// `void name;` discard, regardless of the exact call shape or line count
/// (#12463). Used only to withhold input-flip advice, so it errs wide.
pub(crate) fn replaced_call_with_discard(new: &str, old: Option<&str>) -> bool {
    let new = new.trim();
    let is_discard = new
        .strip_prefix("void ")
        .and_then(|rest| rest.strip_suffix(';'))
        .is_some_and(|name| {
            let name = name.trim();
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
        });
    is_discard
        && old.is_some_and(|old| {
            let old = old.trim();
            old.ends_with(';') && old.contains('(') && !old.starts_with("void ")
        })
}

/// Read a whole removed method-call statement and its replacement discard.
pub(crate) fn removed_method_call(new: &str, old: Option<&str>) -> Option<RemovedMethodCall> {
    let new_len = new.len();
    let combined = format!("{new}\n{}", old?);
    super::parse::parse_on_worker(
        Path::new("removed-call.ts"),
        &combined,
        move |_, source, allocator| {
            let new = Parser::new(allocator, &source[..new_len], SourceType::ts()).parse();
            let old = Parser::new(allocator, &source[new_len + 1..], SourceType::ts()).parse();
            if !new.errors.is_empty()
                || !old.errors.is_empty()
                || new.program.body.len() != 1
                || old.program.body.len() != 1
            {
                return None;
            }
            let new = &new.program.body[0];
            let old = &old.program.body[0];
            let Statement::ExpressionStatement(discard) = new else {
                return None;
            };
            let Expression::UnaryExpression(unary) = &discard.expression else {
                return None;
            };
            if unary.operator != oxc_ast::ast::UnaryOperator::Void
                || !matches!(&unary.argument, Expression::Identifier(_))
            {
                return None;
            }
            let call = statement_call(old)?;
            let Expression::StaticMemberExpression(member) = &call.callee else {
                return None;
            };
            let Expression::Identifier(receiver) = &member.object else {
                return None;
            };
            if call.optional || member.optional {
                return None;
            }
            // Arguments run before the callee: one that can throw would stop the
            // old test before its count assertion, so neither side discriminates.
            if !call.arguments.iter().all(|argument| {
                argument.as_expression().is_some_and(|expression| {
                    matches!(
                        expression,
                        Expression::Identifier(_)
                            | Expression::StringLiteral(_)
                            | Expression::NumericLiteral(_)
                            | Expression::BooleanLiteral(_)
                            | Expression::NullLiteral(_)
                    ) || matches!(expression, Expression::TemplateLiteral(template)
                        if template.expressions.is_empty())
                })
            }) {
                return None;
            }
            Some(RemovedMethodCall {
                receiver: receiver.name.to_string(),
                method: member.property.name.to_string(),
                argument_names: call
                    .arguments
                    .iter()
                    .filter_map(|argument| match argument.as_expression() {
                        Some(Expression::Identifier(id)) => Some(id.name.to_string()),
                        _ => None,
                    })
                    .collect(),
            })
        },
    )
    .ok()
    .flatten()
}

/// The shared resolver compares module stems, so `./audit.js` reaches the owner
/// `audit.ts`. Under node's type stripping the specifier names the real file, so
/// a written extension must be the owner's own or a sibling module is spied.
fn owner_import_matches(
    import: &TypeScriptImport,
    test_file: &Path,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let written = import
        .source
        .rsplit('/')
        .next()
        .and_then(|segment| segment.rsplit_once('.'))
        .map(|(_, extension)| extension)
        .filter(|extension| {
            matches!(
                *extension,
                "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
            )
        });
    if let Some(written) = written
        && owner.file.extension().and_then(|value| value.to_str()) != Some(written)
    {
        return false;
    }
    super::related_tests::import_source_matches_owner(
        import,
        test_file,
        owner,
        alias_map,
        workspace_root,
    )
}

fn statement_call<'s, 'a>(
    statement: &'s Statement<'a>,
) -> Option<&'s oxc_ast::ast::CallExpression<'a>> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    match &statement.expression {
        Expression::CallExpression(call) if !call.optional => Some(call),
        _ => None,
    }
}

fn identifier<'s, 'a>(expression: &'s Expression<'a>) -> Option<&'s str> {
    match expression {
        Expression::Identifier(id) => Some(id.name.as_str()),
        _ => None,
    }
}

fn imported(test: &TypeScriptTest, local: &str, module: &str, name: &str) -> bool {
    !shadowed(test, local)
        && !test
            .written_locals_in_file
            .iter()
            .any(|written| written == local)
        && test.imports_in_file.iter().any(|import| {
            !import.namespace
                && import.local == local
                && import.source == module
                && import.imported.as_deref() == Some(name)
        })
}

/// Require a direct owner import and one inline zero-parameter callback.
/// Aliases, context mocks, async callbacks, resets/restores and nested control
/// flow are intentionally outside this witness.
pub(crate) fn call_count_pins_removed_call(
    removed: &RemovedMethodCall,
    changed_line: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let receiver = removed.receiver.as_str();
    let method = removed.method.as_str();
    if owner.arity != Some(owner.params.len())
        || !straight_line_owner(owner, receiver, &removed.argument_names, changed_line)
    {
        return false;
    }
    let Some(module_method_is_noop) =
        module_bindings_are_exported(owner, receiver, method, workspace_root)
    else {
        return false;
    };
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| {
            let test = candidate.test;
            if shadowed(test, &owner.name)
                || test
                    .written_locals_in_file
                    .iter()
                    .any(|local| local == &owner.name)
                || !imported(test, "mock", "node:test", "mock")
                || !imported(test, "test", "node:test", "test")
                || !test.imports_in_file.iter().any(|import| {
                    import.local == owner.name
                        && import.imported.as_deref() == Some(owner.name.as_str())
                        && owner_import_matches(
                            import,
                            &test.file,
                            owner,
                            alias_map,
                            workspace_root,
                        )
                })
            {
                return false;
            }
            let Some(root) = workspace_root else {
                return false;
            };
            let Some(test_source) = admitted_source(root, &test.file) else {
                return false;
            };
            let owned_test = test.clone();
            let owned_owner = owner.clone();
            let receiver = receiver.to_string();
            let method = method.to_string();
            let alias_map = alias_map.cloned();
            let workspace_root = workspace_root.map(Path::to_path_buf);
            super::parse::parse_on_worker(&test.file, &test_source, move |_, source, allocator| {
                let test = &owned_test;
                let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
                if !parsed.errors.is_empty() {
                    return false;
                }
                let mut registration = None;
                for statement in &parsed.program.body {
                    if let Statement::ImportDeclaration(import) = statement {
                        let module = import.source.value.as_str();
                        if module != "node:test"
                            && module != "node:assert/strict"
                            && !test.imports_in_file.iter().any(|fact| {
                                fact.source == module
                                    && owner_import_matches(
                                        fact,
                                        &test.file,
                                        &owned_owner,
                                        alias_map.as_ref(),
                                        workspace_root.as_deref(),
                                    )
                            })
                        {
                            return false;
                        }
                        continue;
                    }
                    let Some(call) = statement_call(statement) else {
                        return false;
                    };
                    let span = call.span();
                    if registration.is_some()
                        || source.get(span.start as usize..span.end as usize)
                            != Some(test.body_text.as_str())
                    {
                        return false;
                    }
                    registration = Some(call);
                }
                let Some(registration) = registration else {
                    return false;
                };
                if identifier(&registration.callee) != Some("test")
                    || registration.arguments.len() != 2
                    || !matches!(
                        registration.arguments.first(),
                        Some(Argument::StringLiteral(_))
                    )
                {
                    return false;
                }
                let Some(Argument::ArrowFunctionExpression(callback)) =
                    registration.arguments.get(1)
                else {
                    return false;
                };
                if callback.r#async
                    || callback.expression
                    || !callback.params.items.is_empty()
                    || callback.params.rest.is_some()
                {
                    return false;
                }
                sequence_pins(
                    &callback.body.statements,
                    source,
                    test,
                    (&receiver, &method, module_method_is_noop),
                    &owned_owner,
                    alias_map.as_ref(),
                    workspace_root.as_deref(),
                )
            })
            .unwrap_or(false)
        })
}

/// No executable statement can sit between registration, invocation and count.
/// Const object declarations are allowed only before registration. This makes
/// rebinding, receiver escape, direct calls, restore/reset and conditional spy
/// installation refusals rather than guesses about value identity.
fn sequence_pins(
    statements: &[Statement<'_>],
    source: &str,
    test: &TypeScriptTest,
    removed: (&str, &str, bool),
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let (receiver, method, module_method_is_noop) = removed;
    let mut locals = Vec::new();
    let mut spy: Option<(String, String)> = None;
    let mut invoked = false;
    for (index, statement) in statements.iter().enumerate() {
        if let Statement::VariableDeclaration(declaration) = statement {
            if spy.is_some()
                || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
                || declaration.declarations.len() != 1
            {
                return false;
            }
            let declaration = &declaration.declarations[0];
            let Some(local) = super::owners::binding_identifier_name(&declaration.id) else {
                return false;
            };
            if locals.iter().any(|(name, _)| name == local)
                || ["mock", "assert", "test", owner.name.as_str()].contains(&local)
            {
                return false;
            }
            let Some(init) = &declaration.init else {
                return false;
            };
            match init {
                Expression::ObjectExpression(object) => {
                    if !plain_object(object) {
                        return false;
                    }
                    locals.push((local.to_string(), object_method_witness(object, method)));
                }
                Expression::CallExpression(call) => {
                    let Expression::StaticMemberExpression(member) = &call.callee else {
                        return false;
                    };
                    if identifier(&member.object) != Some("mock")
                        || member.property.name != "method"
                        || member.optional
                        || call.optional
                        || !matches!(call.arguments.len(), 2 | 3)
                        || call
                            .arguments
                            .get(2)
                            .is_some_and(|argument| !noop_replacement(argument))
                    {
                        return false;
                    }
                    let Some(Argument::Identifier(target)) = call.arguments.first() else {
                        return false;
                    };
                    let Some(Argument::StringLiteral(key)) = call.arguments.get(1) else {
                        return false;
                    };
                    if key.value != method {
                        return false;
                    }
                    let target = target.name.as_str();
                    let parameter = owner.params.iter().any(|param| param == receiver);
                    let original_is_noop = if parameter {
                        let Some((_, Some(original_is_noop))) =
                            locals.iter().find(|(name, _)| name == target)
                        else {
                            return false;
                        };
                        *original_is_noop
                    } else {
                        if target != receiver
                            || shadowed(test, receiver)
                            || locals.iter().any(|(name, _)| name == receiver)
                            || test
                                .written_locals_in_file
                                .iter()
                                .any(|name| name == receiver)
                            || !test.imports_in_file.iter().any(|import| {
                                !import.namespace
                                    && import.local == receiver
                                    && import.imported.as_deref() == Some(receiver)
                                    && owner_import_matches(
                                        import,
                                        &test.file,
                                        owner,
                                        alias_map,
                                        workspace_root,
                                    )
                            })
                        {
                            return false;
                        }
                        module_method_is_noop
                    };
                    // Installing a replacement still requires an existing method.
                    // Without one, the selected original must finish normally.
                    if call.arguments.len() == 2 && !original_is_noop {
                        return false;
                    }
                    spy = Some((local.to_string(), target.to_string()));
                }
                _ => return false,
            }
            continue;
        }
        let Some((binding, target)) = &spy else {
            return false;
        };
        let Some(call) = statement_call(statement) else {
            return false;
        };
        if !invoked {
            if identifier(&call.callee) != Some(owner.name.as_str()) {
                return false;
            }
            // No argument may execute code, mutate or expose the receiver.
            let receiver_position = owner.params.iter().position(|param| param == receiver);
            if call.arguments.len() != owner.params.len()
                || call
                    .arguments
                    .iter()
                    .enumerate()
                    .any(|(position, argument)| {
                        if Some(position) == receiver_position {
                            return false;
                        }
                        !matches!(
                            argument,
                            Argument::StringLiteral(_)
                                | Argument::NumericLiteral(_)
                                | Argument::BooleanLiteral(_)
                                | Argument::NullLiteral(_)
                        )
                    })
            {
                return false;
            }
            if let Some(position) = owner.params.iter().position(|param| param == receiver)
                && !matches!(call.arguments.get(position), Some(Argument::Identifier(id)) if id.name == target.as_str())
            {
                return false;
            }
            invoked = true;
            continue;
        }
        // The only statement after the owner must be the exact count pin.
        if index + 1 != statements.len()
            || !imported(test, "assert", "node:assert/strict", "default")
        {
            return false;
        }
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return false;
        };
        if identifier(&member.object) != Some("assert")
            || !matches!(member.property.name.as_str(), "equal" | "strictEqual")
            || call.arguments.len() != 2
        {
            return false;
        }
        let Some(observed) = call.arguments[0].as_expression() else {
            return false;
        };
        let span = observed.span();
        let Some(observed) = source.get(span.start as usize..span.end as usize) else {
            return false;
        };
        let observed: String = observed.split_whitespace().collect();
        if observed != format!("{binding}.mock.callCount()")
            && observed != format!("{binding}.mock.calls.length")
        {
            return false;
        }
        return matches!(&call.arguments[1], Argument::NumericLiteral(number) if (number.value - 1.0).abs() < f64::EPSILON)
            && test.assertions.iter().any(|assertion| {
                assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    && matches!(assertion.oracle_kind, OracleKind::ExactValue)
                    && assertion.expected_value_or_variant.as_deref() == Some("1")
                    && assertion
                        .observed_expression
                        .as_deref()
                        .is_some_and(|value| {
                            value.split_whitespace().collect::<String>() == observed
                        })
            });
    }
    false
}

/// Keep the removed call on an unconditional path without another call or
/// write that could replace its receiver before the deleted statement.
fn straight_line_owner(
    owner: &TypeScriptOwner,
    receiver: &str,
    argument_names: &[String],
    changed_line: &str,
) -> bool {
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let source = source
        .trim()
        .strip_prefix("export ")
        .unwrap_or(source.trim());
    let owned_owner = owner.clone();
    let receiver = receiver.to_string();
    let argument_names = argument_names.to_vec();
    let changed_line = changed_line.trim().to_string();
    super::parse::parse_on_worker(&owner.file, source, move |_, source, allocator| {
        let owner = &owned_owner;
        let receiver = receiver.as_str();
        let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
        if !parsed.errors.is_empty() || parsed.program.body.len() != 1 { return false; }
        let Statement::FunctionDeclaration(function) = &parsed.program.body[0] else { return false; };
        if function.r#async || function.generator || function.params.items.iter().any(|param| param.initializer.is_some()) { return false; }
        let Some(body) = &function.body else { return false; };
        let mut known = owner.params.clone();
        let mut changed_matches = 0;
        let straight = body.statements.iter().enumerate().all(|(index, statement)| match statement {
            Statement::VariableDeclaration(declaration) => declaration.declarations.iter().all(|declaration| {
                let Some(local) = super::owners::binding_identifier_name(&declaration.id) else { return false; };
                if local == receiver || known.iter().any(|name| name == local)
                    || !declaration.init.as_ref().is_some_and(|value| pure_value(value, owner, receiver, &known)) { return false; }
                known.push(local.to_string());
                true
            }),
            Statement::ExpressionStatement(statement) => {
                let span = statement.span();
                if source.get(span.start as usize..span.end as usize).map(str::trim) == Some(changed_line.as_str()) {
                    changed_matches += 1;
                    // The deleted arguments are evaluated at this position, not
                    // after later declarations in the replacement owner.
                    if !argument_names.iter().all(|name| known.contains(name)) { return false; }
                }
                matches!(&statement.expression,
                    Expression::UnaryExpression(unary) if unary.operator == oxc_ast::ast::UnaryOperator::Void
                        && matches!(&unary.argument, Expression::Identifier(id) if known.iter().any(|name| name == id.name.as_str())))
            },
            Statement::ReturnStatement(statement) => index + 1 == body.statements.len() && statement.argument.as_ref().is_none_or(|value| pure_value(value, owner, receiver, &known)),
            _ => false,
        });
        straight && changed_matches == 1
    }).unwrap_or(false)
}

fn pure_value(
    expression: &Expression<'_>,
    owner: &TypeScriptOwner,
    receiver: &str,
    known: &[String],
) -> bool {
    match expression {
        Expression::Identifier(id) => known.iter().any(|name| name == id.name.as_str()),
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::TemplateLiteral(template) => {
            template.expressions.iter().all(|value| match value {
                Expression::Identifier(id) => {
                    id.name != receiver
                        && owner.params.iter().any(|param| param == id.name.as_str())
                }
                Expression::StringLiteral(_)
                | Expression::NumericLiteral(_)
                | Expression::BooleanLiteral(_)
                | Expression::NullLiteral(_) => true,
                _ => false,
            })
        }
        _ => false,
    }
}

fn shadowed(test: &TypeScriptTest, local: &str) -> bool {
    test.scope_bindings
        .iter()
        .any(|binding| binding.name == local && !binding.file_level)
}

/// A same-module export name can alias another local. Require a direct const
/// declaration of this binding, reading the admitted source/snapshot under the
/// existing source caps. Re-exports and renamed exports withhold this witness.
fn module_bindings_are_exported(
    owner: &TypeScriptOwner,
    receiver: &str,
    method: &str,
    root: Option<&Path>,
) -> Option<bool> {
    let source = admitted_source(root?, &owner.file)?;
    if !owner
        .source_text
        .as_deref()
        .is_some_and(|text| source.contains(text))
    {
        return None;
    }
    let require_receiver = !owner.params.iter().any(|param| param == receiver);
    let owner_name = owner.name.clone();
    let owner_source = owner.source_text.clone().unwrap_or_default();
    let receiver = receiver.to_string();
    let method = method.to_string();
    super::parse::parse_on_worker(&owner.file, &source, move |_, source, allocator| {
        let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        let mut owner_exported = false;
        let mut receiver_seen = false;
        // Parameter receivers are established by the test-local object instead.
        let mut receiver_method = (!require_receiver).then_some(true);
        let mut guarded = vec![owner_name.as_str()];
        if require_receiver {
            guarded.push(receiver.as_str());
        }
        let mut load = super::module_siblings::LoadOrder::new(&parsed.program);
        for statement in &parsed.program.body {
            // Comments are not statements. Other statements sit beside the
            // owner only when they are inert and never name the owner or the
            // receiver object (#18313).
            if let Statement::ExportNamedDeclaration(export) = statement {
                match &export.declaration {
                    Some(Declaration::FunctionDeclaration(function))
                        if function
                            .id
                            .as_ref()
                            .is_some_and(|id| id.name == owner_name.as_str()) =>
                    {
                        let span = function.span();
                        if owner_exported
                            || source.get(span.start as usize..span.end as usize)
                                != Some(
                                    owner_source
                                        .trim()
                                        .strip_prefix("export ")
                                        .unwrap_or(owner_source.trim()),
                                )
                        {
                            return None;
                        }
                        owner_exported = true;
                        continue;
                    }
                    Some(Declaration::VariableDeclaration(declaration))
                        if declaration.kind == oxc_ast::ast::VariableDeclarationKind::Const
                            && export.source.is_none()
                            && export.specifiers.is_empty()
                            && declaration.declarations.iter().any(|declarator| {
                                super::owners::binding_identifier_name(&declarator.id)
                                    == Some(receiver.as_str())
                            }) =>
                    {
                        let [declaration] = declaration.declarations.as_slice() else {
                            return None;
                        };
                        let Some(Expression::ObjectExpression(object)) = &declaration.init else {
                            return None;
                        };
                        if receiver_seen || !plain_object(object) {
                            return None;
                        }
                        receiver_seen = true;
                        receiver_method = Some(object_method_witness(object, &method)?);
                        continue;
                    }
                    _ => {}
                }
            }
            if !load.admit(statement, source, &guarded) {
                return None;
            }
        }
        if owner_exported {
            receiver_method
        } else {
            None
        }
    })
    .ok()
    .flatten()
}

fn noop_replacement(argument: &Argument<'_>) -> bool {
    let Argument::ArrowFunctionExpression(arrow) = argument else {
        return false;
    };
    if arrow.r#async || !arrow.params.items.is_empty() || arrow.params.rest.is_some() {
        return false;
    }
    if !arrow.expression {
        return arrow.body.statements.is_empty();
    }
    matches!(arrow.body.statements.as_slice(), [Statement::ExpressionStatement(statement)]
        if identifier(&statement.expression) == Some("undefined"))
}

fn admitted_source(root: &Path, file: &Path) -> Option<String> {
    super::bounded_read::read_workspace_sources_capped(
        root,
        &[file.to_path_buf()],
        super::bounded_read::ts_file_read_limit(),
        super::bounded_read::ts_workspace_read_budget(),
    )
    .sources
    .remove(file)
}

fn plain_object(object: &oxc_ast::ast::ObjectExpression<'_>) -> bool {
    object.properties.iter().all(|property| matches!(property,
        ObjectPropertyKind::ObjectProperty(property) if property.kind == oxc_ast::ast::PropertyKind::Init
            && !property.computed && property.method && matches!(&property.value, Expression::FunctionExpression(_))))
}

/// The selected property must exist exactly once. The bool records whether a
/// default spy can call its original without running opaque/throwing code;
/// an admitted explicit no-op replacement may bypass only that body check.
fn object_method_witness(
    object: &oxc_ast::ast::ObjectExpression<'_>,
    method: &str,
) -> Option<bool> {
    let mut selected = None;
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.key.static_name().as_deref() != Some(method) {
            continue;
        }
        if selected.is_some() {
            return None;
        }
        let Expression::FunctionExpression(function) = &property.value else {
            return None;
        };
        selected = Some(noop_method(function));
    }
    selected
}

fn noop_method(function: &oxc_ast::ast::Function<'_>) -> bool {
    if function.r#async || function.generator || function.params.rest.is_some() {
        return false;
    }
    let mut known = Vec::new();
    for parameter in &function.params.items {
        if parameter.initializer.is_some() {
            return false;
        }
        let Some(name) = super::owners::binding_identifier_name(&parameter.pattern) else {
            return false;
        };
        known.push(name);
    }
    let Some(body) = &function.body else {
        return false;
    };
    body.statements.iter().enumerate().all(|(index, statement)| match statement {
        Statement::ExpressionStatement(statement) => matches!(&statement.expression,
            Expression::UnaryExpression(unary) if unary.operator == oxc_ast::ast::UnaryOperator::Void
                && noop_method_value(&unary.argument, &known)),
        Statement::ReturnStatement(statement) => index + 1 == body.statements.len()
            && statement.argument.as_ref().is_none_or(|value| noop_method_value(value, &known)),
        _ => false,
    })
}

fn noop_method_value(value: &Expression<'_>, known: &[&str]) -> bool {
    match value {
        Expression::Identifier(id) => known.contains(&id.name.as_str()),
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        _ => false,
    }
}
