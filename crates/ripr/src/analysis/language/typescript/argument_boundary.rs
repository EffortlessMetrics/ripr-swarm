//! A changed comparison observed through an argument (#18988, #21728).
//!
//! A call can fill a byte array, update a returned object or pass a
//! value to a callback. Read only literal cases where the old result
//! equals the expected value and the edit changes it or throws.
//! The same per-test proof clears the dynamic matcher limitation for that
//! assertion alone.

use super::*;
use oxc_ast::ast::{
    AssignmentOperator, AssignmentTarget, BinaryOperator, ForStatementLeft, IfStatement,
    LogicalOperator, ObjectPropertyKind as Property, PropertyKind, VariableDeclarationKind,
};
use std::collections::BTreeMap;

mod callback;

// As for a returned comparison, reparse only small sets of related tests.
const MAX_CALLBACK_CANDIDATES: usize = 16;

#[derive(Default)]
pub(super) struct Witnesses {
    pub(super) rows: Vec<bool>,
    pub(super) callback_observer: Option<usize>,
    pub(super) unconfirmed_callback: Option<usize>,
}

/// Test indices are local to this finding. Unrelated predicates avoid
/// reparsing the owner and test bodies.
pub(super) fn witnesses(
    family: &ProbeFamily,
    (line, text, previous): (usize, &str, Option<&str>),
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    single_edit_sources: Option<&callback::Sources>,
) -> Witnesses {
    let (Some(previous), Some(source), Some(offset)) = (
        previous,
        owner.source_text.as_deref(),
        line.checked_sub(owner.source_start_line()),
    ) else {
        return Witnesses::default();
    };
    if !matches!(family, ProbeFamily::Predicate)
        || !matches!(owner.owner_kind, OwnerKind::Function)
        || owner.params.len() != 2
        || !text.trim_start().starts_with("if")
        || source.lines().nth(offset).map(str::trim) != Some(text.trim())
    {
        return Witnesses::default();
    }
    let flipped = |old: &str, new: &str| {
        previous.contains(old) && previous.trim().replacen(old, new, 1) == text.trim()
    };
    let capture = if flipped("<=", "<") {
        let Some((sources, root)) = single_edit_sources.zip(workspace_root) else {
            return Witnesses::default();
        };
        if candidates.len() > MAX_CALLBACK_CANDIDATES || !candidates.iter().any(|candidate| matches!(
            candidate.test.assertions.as_slice(), [assertion] if assertion.matcher == "strictEqual"
        )) {
            return Witnesses::default();
        }
        let Some(effect) = callback::changed_capture(owner, line, previous, sources) else {
            return Witnesses::default();
        };
        Some((effect, sources, root))
    } else if flipped("<", "<=") || flipped(">", ">=") {
        None
    } else {
        return Witnesses::default();
    };
    let mut unconfirmed_callback = None;
    let rows: Vec<_> = candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let test = candidate.test;
            let [assertion] = test.assertions.as_slice() else {
                return false;
            };
            if !matches!(
                candidate.relation,
                TypeScriptRelationKind::DirectOwnerCall | TypeScriptRelationKind::ImportedOwnerCall
            ) || assertion.oracle_kind != OracleKind::ExactValue
                || assertion.oracle_strength != OracleStrength::Strong
                || !test.mocks_in_file.is_empty()
                || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
                || !test.imports_in_file.iter().any(|import| {
                    import.local == owner.name
                        && import.imported.as_deref() == Some(owner.name.as_str())
                        && import_source_matches_owner(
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
            if let Some((effect, sources, root)) = &capture {
                if assertion.matcher != "strictEqual" {
                    return false;
                }
                return match effect.observed_by(test, assertion, owner, sources, root) {
                    Some(callback::Observation::Selected) => true,
                    Some(callback::Observation::RunnerUnconfirmed) => {
                        unconfirmed_callback.get_or_insert(index);
                        false
                    }
                    None => false,
                };
            }
            if !matches!(assertion.matcher.as_str(), "toEqual" | "toStrictEqual")
                || test
                    .scope_bindings
                    .iter()
                    .any(|binding| binding.name == "Uint8Array")
                || test
                    .imports_in_file
                    .iter()
                    .any(|import| import.local == "Uint8Array")
            {
                return false;
            }
            let name = owner.name.clone();
            let body = test.body_text.clone();
            let previous = previous.trim().to_owned();
            parse_on_worker(&owner.file, source, move |file, source, allocator| {
                let ty = source_type_for(file);
                let function = Parser::new(allocator, source, ty).parse_expression().ok()?;
                let registration = Parser::new(allocator, &body, SourceType::ts())
                    .parse_expression()
                    .ok()?;
                discriminates(&function, &registration, &name, source, offset, &previous)
            })
            .ok()
            .flatten()
                == Some(true)
        })
        .collect();
    let callback_observer = capture.and_then(|_| rows.iter().position(|&matched| matched));
    Witnesses {
        rows,
        callback_observer,
        unconfirmed_callback: unconfirmed_callback.filter(|_| callback_observer.is_none()),
    }
}

fn identifier<'a>(expr: &'a Expression<'_>) -> Option<&'a str> {
    let Expression::Identifier(id) = expr else {
        return None;
    };
    Some(id.name.as_str())
}

fn integer(expr: &Expression<'_>) -> Option<i64> {
    let Expression::NumericLiteral(number) = expr else {
        return None;
    };
    let value = boundary_input::integer_literal(number.raw.as_deref()?)?;
    boundary_input::is_safe_number_integer(value).then_some(value)
}

fn call<'a>(expr: &'a Expression<'a>, name: &str) -> Option<&'a [Argument<'a>]> {
    let Expression::CallExpression(call) = expr else {
        return None;
    };
    (identifier(&call.callee)? == name && !call.optional).then_some(&call.arguments)
}

fn constant<'a>(statement: &'a Statement<'a>) -> Option<(&'a str, &'a Expression<'a>)> {
    let Statement::VariableDeclaration(declaration) = statement else {
        return None;
    };
    let [item] = declaration.declarations.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(id) = &item.id else {
        return None;
    };
    (declaration.kind == VariableDeclarationKind::Const)
        .then_some((id.name.as_str(), item.init.as_ref()?))
}

fn assertion<'a>(statement: &'a Statement<'a>) -> Option<(&'a Expression<'a>, &'a Expression<'a>)> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let Expression::CallExpression(check) = &statement.expression else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &check.callee else {
        return None;
    };
    let [actual] = call(&member.object, "expect")? else {
        return None;
    };
    let [expected] = check.arguments.as_slice() else {
        return None;
    };
    (matches!(member.property.name.as_str(), "toEqual" | "toStrictEqual")
        && !member.optional
        && !check.optional)
        .then_some((actual.as_expression()?, expected.as_expression()?))
}

fn parameters<'a>(function: &'a Function<'_>) -> Option<(&'a str, &'a str)> {
    let [first, second] = function.params.items.as_slice() else {
        return None;
    };
    let (
        BindingPattern::BindingIdentifier(first_name),
        BindingPattern::BindingIdentifier(second_name),
    ) = (&first.pattern, &second.pattern)
    else {
        return None;
    };
    if function.r#async
        || function.generator
        || function.params.rest.is_some()
        || first.initializer.is_some()
        || second.initializer.is_some()
    {
        return None;
    }
    Some((first_name.name.as_str(), second_name.name.as_str()))
}

fn registration_body<'a>(registration: &'a Expression<'a>) -> Option<&'a [Statement<'a>]> {
    let Expression::CallExpression(test) = registration else {
        return None;
    };
    let [
        Argument::StringLiteral(_),
        Argument::ArrowFunctionExpression(callback),
    ] = test.arguments.as_slice()
    else {
        return None;
    };
    if !matches!(identifier(&test.callee)?, "it" | "test")
        || test.optional
        || callback.r#async
        || !callback.params.items.is_empty()
        || callback.params.rest.is_some()
    {
        return None;
    }
    Some(callback.body.statements.as_slice())
}

fn discriminates(
    function: &Expression<'_>,
    registration: &Expression<'_>,
    name: &str,
    source: &str,
    offset: usize,
    previous: &str,
) -> Option<bool> {
    let Expression::FunctionExpression(function) = function else {
        return None;
    };
    let (object, scalar) = parameters(function)?;
    let [
        Statement::IfStatement(branch),
        writes @ ..,
        Statement::ReturnStatement(ret),
    ] = function.body.as_ref()?.statements.as_slice()
    else {
        return None;
    };
    if identifier(ret.argument.as_ref()?)? != object
        || source[..branch.span.start as usize].matches('\n').count() != offset
    {
        return None;
    }
    // The edited operator must be this comparison's own token. A similar
    // operator in a comment or a sibling expression proves nothing.
    let comparison = match &branch.test {
        Expression::BinaryExpression(test) => test,
        Expression::LogicalExpression(or) => {
            let Expression::BinaryExpression(left) = &or.left else {
                return None;
            };
            left
        }
        _ => return None,
    };
    let operator = comparison.operator.as_str();
    let end = comparison.left.span().end as usize;
    let between = source.get(end..comparison.right.span().start as usize)?;
    let start = end + between.len() - between.trim_start().len();
    if between.trim() != operator
        || !operator.ends_with('=')
        || source[..start].matches('\n').count() != offset
    {
        return None;
    }
    let line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let mut old = source.get(line_start..)?.lines().next()?.to_owned();
    old.remove(start - line_start + operator.len() - 1);
    if old.trim() != previous {
        return None;
    }
    let statements = registration_body(registration)?;
    match &branch.test {
        Expression::LogicalExpression(_) => {
            buffer_case(name, object, scalar, branch, writes, statements)
        }
        Expression::BinaryExpression(comparison)
            if writes.is_empty() && comparison.operator == BinaryOperator::GreaterEqualThan =>
        {
            let field = member(&comparison.right, object)?;
            if identifier(&comparison.left)? != scalar {
                return None;
            }
            let cases = state_cases(name, statements)?;
            let mut witnessed = false;
            for (initial, now, expected) in cases {
                let previous = *initial.get(field)?;
                let apply = |select: bool| {
                    let arm = if select {
                        &branch.consequent
                    } else {
                        branch.alternate.as_ref()?
                    };
                    update(initial.clone(), object, scalar, now, arm)
                };
                // Every earlier row must pass for the loop to reach the witness.
                if apply(now > previous)? != expected {
                    return None;
                }
                if now == previous && apply(true)? != expected {
                    witnessed = true;
                }
            }
            Some(witnessed)
        }
        _ => None,
    }
}

fn member<'a>(expr: &'a Expression<'_>, object: &str) -> Option<&'a str> {
    let Expression::StaticMemberExpression(read) = expr else {
        return None;
    };
    (!read.optional && identifier(&read.object)? == object).then_some(read.property.name.as_str())
}

fn assignment<'a>(
    statement: &'a Statement<'a>,
) -> Option<(&'a AssignmentTarget<'a>, &'a Expression<'a>)> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let Expression::AssignmentExpression(write) = &statement.expression else {
        return None;
    };
    (write.operator == AssignmentOperator::Assign).then_some((&write.left, &write.right))
}

fn plus<'a>(expr: &'a Expression<'a>) -> Option<(&'a Expression<'a>, i64)> {
    let Expression::BinaryExpression(binary) = expr else {
        return None;
    };
    (binary.operator == BinaryOperator::Addition).then_some((&binary.left, integer(&binary.right)?))
}

/// `offset <= 0 || offset + n > buf.length`. The second clause must be
/// false on the previous version, and the writes must produce exactly the
/// bytes the test expects before the edited guard starts throwing.
fn buffer_case(
    name: &str,
    object: &str,
    scalar: &str,
    branch: &IfStatement<'_>,
    writes: &[Statement<'_>],
    statements: &[Statement<'_>],
) -> Option<bool> {
    let Expression::LogicalExpression(or) = &branch.test else {
        return None;
    };
    let (Expression::BinaryExpression(lower), Expression::BinaryExpression(upper)) =
        (&or.left, &or.right)
    else {
        return None;
    };
    let (index, width) = plus(&upper.left)?;
    let Statement::BlockStatement(block) = &branch.consequent else {
        return None;
    };
    let [Statement::ThrowStatement(throw)] = block.body.as_slice() else {
        return None;
    };
    let Expression::NewExpression(error) = &throw.argument else {
        return None;
    };
    if !matches!(identifier(&error.callee)?, "Error" | "RangeError")
        || !matches!(
            error.arguments.as_slice(),
            [] | [Argument::StringLiteral(_)]
        )
        || or.operator != LogicalOperator::Or
        || lower.operator != BinaryOperator::LessEqualThan
        || identifier(&lower.left)? != scalar
        || integer(&lower.right)? != 0
        || upper.operator != BinaryOperator::GreaterThan
        || identifier(index)? != scalar
        || member(&upper.right, object)? != "length"
        || branch.alternate.is_some()
        || writes.is_empty()
    {
        return None;
    }

    let [allocation, invocation, check] = statements else {
        return None;
    };
    let (local, init) = constant(allocation)?;
    let Expression::NewExpression(array) = init else {
        return None;
    };
    let [length] = array.arguments.as_slice() else {
        return None;
    };
    let size = integer(length.as_expression()?)?;
    let Statement::ExpressionStatement(invocation) = invocation else {
        return None;
    };
    let [buffer, at] = call(&invocation.expression, name)? else {
        return None;
    };
    let (actual, expected) = assertion(check)?;
    let Expression::CallExpression(bytes) = expected else {
        return None;
    };
    if matches!(local, "Uint8Array" | "expect")
        || local == name
        || identifier(&array.callee)? != "Uint8Array"
        || size < width
        || identifier(buffer.as_expression()?)? != local
        || integer(at.as_expression()?)? != 0
        || identifier(actual)? != local
        || member(&bytes.callee, "Uint8Array")? != "of"
        || bytes.optional
        || usize::try_from(size).ok()? != bytes.arguments.len()
    {
        return None;
    }
    // Allocate only after the length is bounded by actual argument count.
    let mut filled = vec![0; bytes.arguments.len()];
    for statement in writes {
        let (AssignmentTarget::ComputedMemberExpression(target), value) = assignment(statement)?
        else {
            return None;
        };
        if identifier(&target.object)? != object {
            return None;
        }
        let index = if identifier(&target.expression) == Some(scalar) {
            0
        } else {
            let (index, offset) = plus(&target.expression)?;
            if identifier(index)? != scalar {
                return None;
            }
            usize::try_from(offset).ok()?
        };
        *filled.get_mut(index)? = u8::try_from(integer(value)?).ok()?;
    }
    Some(
        filled
            .iter()
            .zip(&bytes.arguments)
            .all(|(&value, arg)| arg.as_expression().and_then(integer) == Some(i64::from(value))),
    )
}

type Fields = BTreeMap<String, i64>;
type StateCase = (Fields, i64, Fields);

/// Plain own data properties only. Duplicates or spreads could replace
/// the compared value, and accessors could change it between reads.
fn properties<'a>(expr: &'a Expression<'a>) -> Option<BTreeMap<&'a str, &'a Expression<'a>>> {
    let Expression::ObjectExpression(object) = expr else {
        return None;
    };
    let mut values = BTreeMap::new();
    for property in &object.properties {
        let Property::ObjectProperty(property) = property else {
            return None;
        };
        let PropertyKey::StaticIdentifier(key) = &property.key else {
            return None;
        };
        if property.computed
            || property.method
            || property.shorthand
            || property.kind != PropertyKind::Init
            || key.name == "__proto__"
            || values.insert(key.name.as_str(), &property.value).is_some()
        {
            return None;
        }
    }
    Some(values)
}

fn fields(expr: &Expression<'_>) -> Option<Fields> {
    properties(expr)?
        .into_iter()
        .map(|(name, value)| Some((name.to_owned(), integer(value)?)))
        .collect()
}

fn state_cases(name: &str, statements: &[Statement<'_>]) -> Option<Vec<StateCase>> {
    match statements {
        [check] => {
            let (actual, expected) = assertion(check)?;
            let [state, value] = call(actual, name)? else {
                return None;
            };
            Some(vec![(
                fields(state.as_expression()?)?,
                integer(value.as_expression()?)?,
                fields(expected)?,
            )])
        }
        [table, Statement::ForOfStatement(rows)] => {
            let (local, init) = constant(table)?;
            let Expression::ArrayExpression(array) = init else {
                return None;
            };
            let ForStatementLeft::VariableDeclaration(left) = &rows.left else {
                return None;
            };
            let [item] = left.declarations.as_slice() else {
                return None;
            };
            let BindingPattern::ObjectPattern(pattern) = &item.id else {
                return None;
            };
            let Statement::BlockStatement(body) = &rows.body else {
                return None;
            };
            let [check] = body.body.as_slice() else {
                return None;
            };
            let (actual, expected) = assertion(check)?;
            let [state, value] = call(actual, name)? else {
                return None;
            };
            let keys = [
                identifier(state.as_expression()?)?,
                identifier(value.as_expression()?)?,
                identifier(expected)?,
            ];
            if local == name || local == "expect" || rows.r#await || identifier(&rows.right)? != local || left.kind != VariableDeclarationKind::Const
                || pattern.rest.is_some() || pattern.properties.len() != 3 || array.elements.len() > 64
                || keys[0] == keys[1] || keys[0] == keys[2] || keys[1] == keys[2]
                || keys.iter().any(|&key| key == name || key == "expect" || key == local || !pattern.properties.iter().any(|prop|
                    prop.shorthand && !prop.computed && matches!(&prop.value, BindingPattern::BindingIdentifier(id) if id.name == key)
                ))
            { return None }
            array
                .elements
                .iter()
                .map(|element| {
                    let row = properties(element.as_expression()?)?;
                    if row.len() != keys.len() {
                        return None;
                    }
                    Some((
                        fields(row.get(keys[0])?)?,
                        integer(row.get(keys[1])?)?,
                        fields(row.get(keys[2])?)?,
                    ))
                })
                .collect()
        }
        _ => None,
    }
}

/// Only assignments to existing numeric fields, using a literal, the
/// scalar input, or a checked increment of one field.
fn update(
    mut values: Fields,
    object: &str,
    scalar: &str,
    input: i64,
    arm: &Statement<'_>,
) -> Option<Fields> {
    let Statement::BlockStatement(block) = arm else {
        return None;
    };
    for statement in &block.body {
        let (AssignmentTarget::StaticMemberExpression(target), expr) = assignment(statement)?
        else {
            return None;
        };
        if identifier(&target.object)? != object {
            return None;
        }
        let value = if identifier(expr) == Some(scalar) {
            input
        } else if let Some(n) = integer(expr) {
            n
        } else {
            let (field, n) = plus(expr)?;
            let sum = values.get(member(field, object)?)?.checked_add(n)?;
            if !boundary_input::is_safe_number_integer(sum) {
                return None;
            }
            sum
        };
        *values.get_mut(target.property.name.as_str())? = value;
    }
    Some(values)
}
