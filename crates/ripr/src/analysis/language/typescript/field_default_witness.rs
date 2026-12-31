//! #23557: a test that notices the changed default of a destructured field.
//!
//! `function f({ size = 12 }: Props) { return size * 2; }` read by
//! `expect(f({})).toBe(24)`: with literal arguments every name the function
//! binds is one literal, or the default where the call leaves it out. The
//! returned expression then evaluates like the one over plain parameters
//! (#17065). A spread, a rest element, a nested pattern, an argument that is
//! no literal or a body with more than its `return` is not read.

use super::unused_default_guard::{WRAPPERS, owner_versions};
use super::*;
use oxc_ast::ast::{BindingPattern, FormalParameters, FunctionBody, ObjectPropertyKind};

/// One name the parameter list binds.
struct Binding {
    name: String,
    /// Zero-based position of the argument it is read from.
    index: usize,
    /// The property it is read from, when the argument is destructured.
    field: Option<String>,
    default: Option<String>,
    /// Whether the returned expression mentions the name.
    read: bool,
}

struct Signature {
    parameters: usize,
    bindings: Vec<Binding>,
    /// Positions whose whole object defaults to `{}`.
    empty_objects: Vec<usize>,
    returned: String,
}

/// A line that names the test, when one compares the owner's whole result with
/// a literal that only one of the two defaults gives.
pub(super) fn ts_changed_field_default_witness(
    owner: &TypeScriptOwner,
    line: usize,
    (old_line, new_line): (&str, &str),
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let changed = line.checked_sub(owner.start_line)?;
    let change = super::field_default_guard::changed_field_default(
        &owner.file,
        source,
        changed,
        new_line,
        old_line,
    )?;
    let (old_source, new_source) = owner_versions(source, changed, new_line, old_line)?;
    let old = signature(&owner.file, &old_source)?;
    let new = signature(&owner.file, &new_source)?;
    let names: Vec<String> = new
        .bindings
        .iter()
        .filter(|binding| binding.read)
        .map(|binding| binding.name.clone())
        .collect();
    first_exact_call(
        owner,
        candidates,
        alias_map,
        workspace_root,
        |test, assertion, arguments, expected| {
            let splits = literal_eval::expected_literal_splits_default_versions(
                &owner.file,
                &new.returned,
                &names,
                &[],
                &values(&old, arguments)?,
                &values(&new, arguments)?,
                expected,
            );
            (splits == Some(true)).then(|| {
                format!(
                    "The related test `{}` ({}:{}) calls `{}` without `{}` and compares the whole result with `{expected}`; under literal evaluation the old and the new default make `{}` evaluate to different values, so the exact assertion discriminates the changed default.",
                    test.name,
                    test.file.display(),
                    assertion.line,
                    owner.name,
                    change.field,
                    new.returned,
                )
            })
        },
    )
}

/// The first `Some` of `witness` over the exact comparisons of the owner's
/// whole result with a scalar literal. It gets the call's arguments as written
/// and the asserted literal, and must itself refuse an argument whose
/// evaluation can throw or run code.
fn first_exact_call(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    witness: impl Fn(&TypeScriptTest, &TypeScriptAssertion, &[String], &str) -> Option<String>,
) -> Option<String> {
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .find_map(|candidate| {
            let test = candidate.test;
            let code = ts_mask_literals_and_comments(&test.body_text);
            if local_identifier_declared_in_test_body(&test.body_text, &owner.name)
                || code.contains(".resolves")
                || code.contains(".rejects")
            {
                return None;
            }
            let receivers =
                unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
            let bare_is_owner = test.imports_in_file.iter().any(|import| {
                !import.namespace
                    && import.local == owner.name
                    && import.imported.as_deref() == Some(owner.name.as_str())
                    && import_source_matches_owner(
                        import,
                        &test.file,
                        owner,
                        alias_map,
                        workspace_root,
                    )
            });
            let aliases = import_alias_owner_locals(test, owner, alias_map, workspace_root);
            let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
            test.assertions.iter().find_map(|assertion| {
                let expected = exact_literal(assertion)?;
                let arguments =
                    ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)?;
                if !observes_imported_owner_result(
                    test,
                    assertion,
                    owner,
                    &receivers,
                    bare_is_owner,
                    &aliases,
                ) {
                    return None;
                }
                witness(test, assertion, &arguments, expected)
            })
        })
}

/// The scalar literal a strict equality compares with.
fn exact_literal(assertion: &TypeScriptAssertion) -> Option<&str> {
    let strict = matches!(
        assertion.matcher.as_str(),
        "toBe" | "toEqual" | "toStrictEqual"
    ) || assertion.compares_reference_identity;
    let expected = assertion.expected_value_or_variant.as_deref()?.trim();
    (strict
        && matches!(assertion.oracle_kind, OracleKind::ExactValue)
        && assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
        && assertion.mock_payload.is_none()
        && assertion.error_payload.is_none()
        && is_scalar_literal(expected))
    .then_some(expected)
}

/// The literal each name the returned expression reads holds for a call with
/// these arguments. The other names must bind without running code too.
fn values(signature: &Signature, arguments: &[String]) -> Option<Vec<Option<String>>> {
    // An argument that no name reads could still throw.
    if arguments.len() > signature.parameters {
        return None;
    }
    let mut values = Vec::new();
    for binding in &signature.bindings {
        let argument = arguments.get(binding.index);
        let passed = match (&binding.field, argument) {
            (None, argument) => argument.cloned(),
            (Some(field), Some(argument)) => literal_field(argument, field)?,
            (Some(_), None) if signature.empty_objects.contains(&binding.index) => None,
            (Some(_), None) => return None,
        };
        // `f({})` finds `Object.prototype.toString`, so no default applies.
        if passed.is_none() && binding.read && binding.field.as_deref().is_some_and(is_inherited) {
            return None;
        }
        let value = passed.or_else(|| binding.default.clone());
        if value
            .as_deref()
            .map_or(binding.read, |value| !is_scalar_literal(value.trim()))
        {
            return None;
        }
        if binding.read {
            values.push(value);
        }
    }
    Some(values)
}

/// Whether every object has a property of this name without writing one.
fn is_inherited(field: &str) -> bool {
    matches!(
        field,
        "constructor"
            | "toString"
            | "toLocaleString"
            | "valueOf"
            | "hasOwnProperty"
            | "isPrototypeOf"
            | "propertyIsEnumerable"
            | "__proto__"
            | "__defineGetter__"
            | "__defineSetter__"
            | "__lookupGetter__"
            | "__lookupSetter__"
    )
}

/// The text of `field` in an object literal of plain keys. The outer `None`
/// is an argument that is no such literal.
fn literal_field(argument: &str, field: &str) -> Option<Option<String>> {
    let text = format!("({argument})");
    let allocator = Allocator::default();
    let mut expression = Parser::new(&allocator, &text, SourceType::ts())
        .parse_expression()
        .ok()?;
    while let Expression::ParenthesizedExpression(inner) = expression {
        expression = inner.unbox().expression;
    }
    let Expression::ObjectExpression(object) = expression else {
        return None;
    };
    let mut found = None;
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        let key = property.key.static_name().filter(|_| !property.computed)?;
        let span = property.value.span();
        let value = text.get(span.start as usize..span.end as usize)?;
        // Building the argument must neither throw nor run code.
        if key == "__proto__" || !is_scalar_literal(value) {
            return None;
        }
        if key == field {
            found = Some(value.to_string());
        }
    }
    Some(found)
}

/// The bindings and the one returned expression of the function or arrow the
/// source starts with.
fn signature(file: &Path, source: &str) -> Option<Signature> {
    let (prefix, suffix) = WRAPPERS[0];
    parse_on_worker(
        file,
        &format!("{prefix}{source}{suffix}"),
        move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut reader = SignatureReader {
                source: text,
                entered: false,
                found: None,
            };
            oxc_ast_visit::Visit::visit_program(&mut reader, &parsed.program);
            reader.found
        },
    )
    .ok()
    .flatten()
}

struct SignatureReader<'s> {
    source: &'s str,
    entered: bool,
    found: Option<Signature>,
}

impl SignatureReader<'_> {
    fn text(&self, span: oxc_span::Span) -> Option<String> {
        self.source
            .get(span.start as usize..span.end as usize)
            .map(str::to_string)
    }

    fn read(&self, params: &FormalParameters<'_>, body: &FunctionBody<'_>) -> Option<Signature> {
        if params.rest.is_some() || !body.directives.is_empty() {
            return None;
        }
        let [statement] = body.statements.as_slice() else {
            return None;
        };
        let returned = match statement {
            Statement::ReturnStatement(statement) => statement.argument.as_ref()?.span(),
            Statement::ExpressionStatement(statement) => statement.expression.span(),
            _ => return None,
        };
        let returned = self.text(returned)?;
        let mut bindings = Vec::new();
        let mut empty_objects = Vec::new();
        for (index, item) in params.items.iter().enumerate() {
            let initializer = item.initializer.as_deref();
            match &item.pattern {
                BindingPattern::BindingIdentifier(name) => bindings.push(Binding {
                    read: ts_mentions_identifier(&returned, &name.name),
                    name: name.name.to_string(),
                    index,
                    field: None,
                    default: match initializer {
                        Some(value) => Some(self.text(value.span())?),
                        None => None,
                    },
                }),
                BindingPattern::ObjectPattern(pattern)
                    if pattern.rest.is_none() && !pattern.properties.is_empty() =>
                {
                    match initializer {
                        Some(Expression::ObjectExpression(object))
                            if object.properties.is_empty() =>
                        {
                            empty_objects.push(index);
                        }
                        Some(_) => return None,
                        None => {}
                    }
                    for property in &pattern.properties {
                        let field = property.key.static_name().filter(|_| !property.computed)?;
                        let (target, default) = match &property.value {
                            BindingPattern::AssignmentPattern(value) => {
                                (&value.left, Some(self.text(value.right.span())?))
                            }
                            other => (other, None),
                        };
                        let BindingPattern::BindingIdentifier(name) = target else {
                            return None;
                        };
                        bindings.push(Binding {
                            read: ts_mentions_identifier(&returned, &name.name),
                            name: name.name.to_string(),
                            index,
                            field: Some(field.to_string()),
                            default,
                        });
                    }
                }
                _ => return None,
            }
        }
        Some(Signature {
            parameters: params.items.len(),
            bindings,
            empty_objects,
            returned,
        })
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for SignatureReader<'_> {
    fn enter_node(&mut self, kind: oxc_ast::ast_kind::AstKind<'a>) {
        use oxc_ast::ast_kind::AstKind;
        if self.entered {
            return;
        }
        match kind {
            AstKind::Function(function) => {
                self.entered = true;
                self.found = function
                    .body
                    .as_deref()
                    .filter(|body| {
                        !function.r#async
                            && !function.generator
                            && matches!(
                                body.statements.first(),
                                Some(Statement::ReturnStatement(_))
                            )
                    })
                    .and_then(|body| self.read(&function.params, body));
            }
            AstKind::ArrowFunctionExpression(arrow) => {
                self.entered = true;
                let returns = arrow.expression
                    || matches!(
                        arrow.body.statements.first(),
                        Some(Statement::ReturnStatement(_))
                    );
                self.found = (!arrow.r#async && returns)
                    .then(|| self.read(&arrow.params, &arrow.body))
                    .flatten();
            }
            _ => {}
        }
    }
}
