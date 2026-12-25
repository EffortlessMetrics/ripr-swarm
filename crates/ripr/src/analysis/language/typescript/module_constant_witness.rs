//! #20531: value-aware discrimination for a changed module constant that the
//! related tests reach only through a function of its own module.
//!
//! `const LIMIT = 100` changed to `101` and read by
//! `export function f(x) { return x + LIMIT; }` is not called by any test, so
//! the ladder reads an exact assertion on `f(1)` as unknown: it cannot say
//! whether the function carries the constant to the assertion. When the
//! function's body is one returned expression over its parameters and that
//! constant, the expression can be evaluated on the literal call arguments
//! with the old and with the new value, which settles the question.
//! Everything outside that closed envelope keeps the unknown reading.

use super::*;
use oxc_ast::ast::{BindingPattern, Declaration, FormalParameters, FunctionBody};

/// What the assertions on the reading function say about the changed value.
pub(crate) enum ConstantReading {
    /// An exact assertion holds for one of the two values and not the other.
    Discriminated(String),
    /// Every exact assertion gives the same outcome for both values.
    Undiscriminated(String),
}

/// An exported function whose body is one returned expression.
struct Reader {
    name: String,
    params: Vec<String>,
    returned: String,
}

/// The literal of `[export] const NAME[: T] = <literal>;`, and the text before
/// it, when the whole line is that declaration.
fn constant_literal<'a>(line: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let line = line.trim();
    let (head, value) = line.split_once('=')?;
    let declared = head
        .trim_start()
        .strip_prefix("export ")
        .unwrap_or(head)
        .trim_start()
        .strip_prefix("const ")?;
    let declared = declared.split(':').next()?.trim();
    let value = value.trim();
    let value = value.strip_suffix(';').unwrap_or(value).trim_end();
    (declared == name && is_scalar_literal(value)).then_some((head, value))
}

/// The parameter names, when each is a plain required identifier.
fn plain_params(params: &FormalParameters<'_>) -> Option<Vec<String>> {
    if params.rest.is_some() {
        return None;
    }
    params
        .items
        .iter()
        .map(|param| {
            if param.initializer.is_some() || param.optional {
                return None;
            }
            super::owners::binding_identifier_name(&param.pattern).map(str::to_string)
        })
        .collect()
}

/// The text of the expression in a body that is exactly `return <expression>;`.
fn returned_text(body: &FunctionBody<'_>, source: &str) -> Option<String> {
    let [Statement::ReturnStatement(statement)] = body.statements.as_slice() else {
        return None;
    };
    if !body.directives.is_empty() {
        return None;
    }
    let span = statement.argument.as_ref()?.span();
    source
        .get(span.start as usize..span.end as usize)
        .map(str::to_string)
}

/// Every `export function` / `export const = (..) =>` of the module that is
/// synchronous and returns one expression naming `constant`, and none of whose
/// parameters shadows it.
fn readers(file: &Path, source: &str, constant: &str) -> Option<Vec<Reader>> {
    let constant = constant.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut found = Vec::new();
        let mut push = |name: &str, params: Option<Vec<String>>, returned: Option<String>| {
            let (Some(params), Some(returned)) = (params, returned) else {
                return;
            };
            if !params.is_empty()
                && !params.contains(&constant)
                && ts_mentions_identifier(&ts_mask_literals_and_comments(&returned), &constant)
            {
                found.push(Reader {
                    name: name.to_string(),
                    params,
                    returned,
                });
            }
        };
        for statement in &parsed.program.body {
            let Statement::ExportNamedDeclaration(export) = statement else {
                continue;
            };
            match &export.declaration {
                Some(Declaration::FunctionDeclaration(function))
                    if !function.r#async && !function.generator =>
                {
                    if let (Some(id), Some(body)) = (&function.id, &function.body) {
                        push(
                            id.name.as_str(),
                            plain_params(&function.params),
                            returned_text(body, source),
                        );
                    }
                }
                Some(Declaration::VariableDeclaration(variable)) if variable.kind.is_const() => {
                    for declarator in &variable.declarations {
                        let (
                            BindingPattern::BindingIdentifier(id),
                            Some(Expression::ArrowFunctionExpression(arrow)),
                        ) = (&declarator.id, &declarator.init)
                        else {
                            continue;
                        };
                        if arrow.r#async {
                            continue;
                        }
                        let returned = match arrow.body.statements.first() {
                            Some(Statement::ExpressionStatement(value)) if arrow.expression => {
                                let span = value.expression.span();
                                source
                                    .get(span.start as usize..span.end as usize)
                                    .map(str::to_string)
                            }
                            _ => returned_text(&arrow.body, source),
                        };
                        push(id.name.as_str(), plain_params(&arrow.params), returned);
                    }
                }
                _ => {}
            }
        }
        Some(found)
    })
    .ok()
    .flatten()
}

/// How the related tests' exact assertions read the edit from the old to the
/// new value of the module constant `owner`. `None` when any strong assertion,
/// call or function falls outside the evaluated envelope and none
/// discriminates.
pub(crate) fn read(
    owner: &TypeScriptOwner,
    old_line: &str,
    new_line: &str,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<ConstantReading> {
    let (old_head, old_value) = constant_literal(old_line, &owner.name)?;
    let (new_head, new_value) = constant_literal(new_line, &owner.name)?;
    if old_head != new_head || old_value == new_value {
        return None;
    }
    let source = super::bounded_read::normalize_crlf(super::read_source_text(
        &workspace_root?.join(&owner.file),
    )?);
    let readers = readers(&owner.file, &source, &owner.name)?;
    if readers.is_empty() {
        return None;
    }
    let mut unread = false;
    let mut same: Option<String> = None;
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        // A module or function stand-in can replace the reader.
        let code = ts_mask_literals_and_comments(&test.body_text);
        if !test.mocks_in_file.is_empty() || code.contains(".resolves") || code.contains(".rejects")
        {
            unread = true;
            continue;
        }
        for assertion in &test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                continue;
            }
            let read = readers.iter().find_map(|reader| {
                let local = test.imports_in_file.iter().find(|import| {
                    !import.namespace
                        && import.imported.as_deref() == Some(reader.name.as_str())
                        && import_source_matches_owner(
                            import,
                            &test.file,
                            owner,
                            alias_map,
                            workspace_root,
                        )
                })?;
                if local_identifier_declared_in_test_body(&test.body_text, &local.local) {
                    return None;
                }
                split(
                    test,
                    assertion,
                    owner,
                    reader,
                    &local.local,
                    [old_value, new_value],
                )
                .map(|splits| (reader, splits))
            });
            match read {
                Some((reader, true)) => {
                    return Some(ConstantReading::Discriminated(format!(
                        "The related test `{}` ({}:{}) compares the whole result of `{}` with `{}`; under literal evaluation `{}` gives a different result for `{} = {old_value}` and `{} = {new_value}`, so the exact assertion discriminates the changed constant.",
                        test.name,
                        test.file.display(),
                        assertion.line,
                        reader.name,
                        assertion.expected_value_or_variant.as_deref()?.trim(),
                        reader.returned,
                        owner.name,
                        owner.name,
                    )));
                }
                Some((reader, false)) => {
                    same.get_or_insert_with(|| reader.name.clone());
                }
                None => unread = true,
            }
        }
    }
    if unread {
        return None;
    }
    same.map(|reader| {
        ConstantReading::Undiscriminated(format!(
            "The exact assertions on `{reader}` give the same outcome for `{} = {old_value}` and `{} = {new_value}`; add an input for which `{reader}` returns a different result for the two values, and assert that result.",
            owner.name, owner.name,
        ))
    })
}

/// Whether the assertion's expected literal holds for exactly one of the two
/// constant values, when it compares the whole result of one call of `reader`
/// with literal arguments.
fn split(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    reader: &Reader,
    local: &str,
    [old_value, new_value]: [&str; 2],
) -> Option<bool> {
    let expected = assertion.expected_value_or_variant.as_deref()?.trim();
    if !matches!(assertion.oracle_kind, OracleKind::ExactValue)
        || !super::default_parameter_witness::strict_primitive_equality(assertion)
        || assertion.mock_payload.is_some()
        || assertion.error_payload.is_some()
        || !is_scalar_literal(expected)
    {
        return None;
    }
    let arguments = ts_observed_owner_call_arguments(test, assertion, &[local], owner, &[])?;
    if arguments.len() != reader.params.len()
        || !arguments
            .iter()
            .all(|argument| is_scalar_literal(argument.trim()))
    {
        return None;
    }
    // The constant is one more value the expression reads.
    let mut params = reader.params.clone();
    params.push(owner.name.clone());
    let values = |constant: &str| {
        let mut values = vec![None; reader.params.len()];
        values.push(Some(constant.to_string()));
        values
    };
    literal_eval::expected_literal_splits_default_versions(
        &owner.file,
        &reader.returned,
        &params,
        &arguments,
        &values(old_value),
        &values(new_value),
        expected,
    )
}
