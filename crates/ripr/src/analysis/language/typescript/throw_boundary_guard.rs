//! A throw test at the exact boundary input of a changed throw guard.
//!
//! `if (n <= 0) throw new RangeError("bad")` changed to `n < 0` stops
//! throwing for `n == 0` and for nothing else. `expect(() => f(0)).toThrow()`
//! passes before the change and fails after it, so that one test is the
//! check the gap asks for, even though `toThrow` alone reads as a broad
//! error check. The reverse edit starts throwing for `n == 0` alone, and the
//! same test then fails before the change and passes after it (#21886).
//!
//! A one-line `if (<one comparison>) throw ...` can be read directly.
//! With an operator-only edit and a parsed first statement, the throw
//! may also stand alone in a block, the check may name the literal message of
//! a built-in error, and the callback may be a block that holds only the call.
//! The owner must contain no other
//! `throw`, the test must call the owner with literal arguments only, and no
//! assertion in that test may be negated. The literal argument for the
//! compared parameter must equal the boundary literal, so a throw test at
//! another input credits nothing and is not shown as a strong related test.

use super::*;

mod advice;
pub(crate) use advice::ts_boundary_throw_argument;

/// Matchers that assert only that the call throws (or rejects).
const THROW_MATCHERS: [&str; 2] = ["toThrow", "toThrowError"];

fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// `Some(class)` when `line_text` is one `if (<comparison>) throw ...` line:
/// `class` is the identifier after `throw new`, when there is one. `None`
/// for any other shape, including a condition joined with `&&`, `||` or
/// `??` and a throw that sits on a later line.
/// `true` when `line_text` is one `if (<comparison>) throw ...` line.
pub(crate) fn line_is_guarded_throw(line_text: &str) -> bool {
    guarded_throw_class(line_text).is_some()
}

/// The raised expression after `throw` on a one-line `if (…) throw …` line.
pub(crate) fn guarded_throw_operand(line_text: &str) -> Option<String> {
    let masked = ts_mask_literals_and_comments(line_text);
    if masked.len() != line_text.len() {
        return None;
    }
    guarded_throw_tail(line_text, &masked).map(|tail| tail.operand.to_string())
}

struct GuardedThrowTail<'a> {
    operand: &'a str,
    class: Option<String>,
}

fn guarded_throw_tail<'a>(line_text: &'a str, masked: &'a str) -> Option<GuardedThrowTail<'a>> {
    let code = masked.trim();
    let code = code.strip_prefix("} else").map_or(code, str::trim_start);
    let code = code.strip_prefix("else").map_or(code, str::trim_start);
    let after_if = code.strip_prefix("if")?.trim_start();
    if !after_if.starts_with('(') {
        return None;
    }
    let mut depth = 0_usize;
    let mut close = None;
    for (offset, c) in after_if.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let condition = &after_if[1..close];
    if ["&&", "||", "??"]
        .iter()
        .any(|joiner| condition.contains(joiner))
    {
        return None;
    }
    let rest = after_if[close + 1..].trim_start();
    let after_throw = rest.strip_prefix("throw")?;
    if after_throw.starts_with(is_identifier_char) {
        return None;
    }
    let tail_len = after_throw.trim_end().len();
    let trailing = masked.len() - masked.trim_end().len();
    let tail_start = line_text.len() - trailing - tail_len;
    let operand = line_text
        .get(tail_start..line_text.len() - trailing)?
        .trim_end_matches(';')
        .trim();
    let class = operand
        .strip_prefix("new ")
        .map(str::trim_start)
        .and_then(leading_identifier)
        .map(str::to_string);
    Some(GuardedThrowTail { operand, class })
}

fn guarded_throw_class(line_text: &str) -> Option<Option<String>> {
    let masked = ts_mask_literals_and_comments(line_text);
    if masked.len() != line_text.len() {
        return None;
    }
    Some(guarded_throw_tail(line_text, &masked)?.class)
}

/// `true` when the only failure source the owner text shows is its one
/// `throw`: no second `throw`, and nothing that can reject or throw through
/// another route, so a call at the boundary cannot fail identically whatever
/// the guard says. Conservative syntactic rule (RIPR-SPEC-0097): any
/// `Promise.`, `new Promise`, `reject`, `await`, `yield`, `.then(` or `.catch(` in the masked
/// owner text declines. Failures inside a called helper are not visible
/// here and stay with the weak reading.
fn owner_has_single_throw(owner_source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(owner_source);
    let keyword = |word: &str| {
        masked
            .match_indices(word)
            .filter(|(index, _)| {
                let before = masked[..*index].chars().next_back();
                let after = masked[index + word.len()..].chars().next();
                !before.is_some_and(is_identifier_char) && !after.is_some_and(is_identifier_char)
            })
            .count()
    };
    let other_failure_route = masked.contains("Promise.")
        || masked.contains("new Promise")
        || masked.contains("reject")
        || masked.contains(".then(")
        || masked.contains(".catch(")
        || keyword("await") > 0
        || keyword("yield") > 0;
    keyword("throw") == 1 && !other_failure_route
}

/// The boundary the changed guard compares: the index of the owner
/// parameter and the numeric literal it is compared with, from a condition
/// `param OP 5` or `5 OP param`. `None` when the condition is anything else.
fn guard_boundary(line_text: &str, owner: &TypeScriptOwner) -> Option<(usize, String)> {
    let masked = ts_mask_literals_and_comments(line_text);
    let code = masked.trim();
    let code = code.strip_prefix("} else").map_or(code, str::trim_start);
    let code = code.strip_prefix("else").map_or(code, str::trim_start);
    let after_if = code.strip_prefix("if")?.trim_start();
    let mut depth = 0_usize;
    let mut close = None;
    for (offset, c) in after_if.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let condition = after_if.get(1..close?)?;
    let (lhs, rhs) = ["===", "!==", "<=", ">=", "==", "!=", "<", ">"]
        .iter()
        .find_map(|op| condition.split_once(op))?;
    let (lhs, rhs) = (lhs.trim(), rhs.trim());
    let param_index = |name: &str| owner.params.iter().position(|param| param == name);
    let literal = |text: &str| {
        (!text.ends_with('n'))
            .then(|| numeric_literal_value(text))
            .flatten()
    };
    match (
        param_index(lhs),
        literal(rhs),
        param_index(rhs),
        literal(lhs),
    ) {
        (Some(index), Some(value), _, _) | (_, _, Some(index), Some(value)) => Some((index, value)),
        _ => None,
    }
}

/// `true` when every `expect(<observed>)` in the test body carries a
/// `.rejects` modifier of its own, so a rejecting check on one call cannot
/// stand for a synchronous throw check on another.
fn observed_always_rejects(body_text: &str, observed: &str) -> bool {
    let compact = |text: &str| -> String {
        ts_mask_literals_and_comments(text)
            .split_whitespace()
            .collect()
    };
    let body = compact(body_text);
    let needle = format!("expect({})", compact(observed));
    let mut seen = 0_usize;
    for (index, _) in body.match_indices(&needle) {
        seen += 1;
        if !body[index + needle.len()..].starts_with(".rejects.") {
            return false;
        }
    }
    seen > 0
}

struct ChangedThrow {
    class: Option<String>,
    /// The literal message of a built-in error, which `toThrow("..")` reads as
    /// a substring.
    message: Option<String>,
    /// On the version where the boundary input passes the guard, the code after
    /// it may throw as well, such as `new Array(n - 101)`. Only the message, or
    /// a class of the project, then tells the two versions apart.
    rest_may_throw: bool,
    /// That code calls something. Without a call it can still throw a
    /// `TypeError` or a `ReferenceError`, but none of the other classes.
    rest_calls: bool,
    // A broad throw check alone cannot distinguish another exception once
    // an integer size of zero is accepted by the owner.
    integer_snapshot: Option<(String, String)>,
}

/// At zero, the integer check is false and only the edited comparison can
/// enter this throw. Require its literal Vitest error rendering. For example,
/// an allocation after the guard can still throw a RangeError (#18988).
fn integer_error_snapshot(
    branch: &oxc_ast::ast::LogicalExpression<'_>,
    thrown: &Expression<'_>,
    source: &str,
) -> Option<(String, String)> {
    use oxc_ast::ast::{BinaryOperator, LogicalOperator};
    let Expression::BinaryExpression(test) = &branch.right else {
        return None;
    };
    let (Expression::Identifier(param), Expression::NumericLiteral(bound)) =
        (&test.left, &test.right)
    else {
        return None;
    };
    if branch.operator != LogicalOperator::Or
        || test.operator != BinaryOperator::LessThan
        || bound.value != 0.0
        || branch.left.span().source_text(source) != format!("!Number.isInteger({})", param.name)
    {
        return None;
    }
    let Expression::NewExpression(new) = thrown else {
        return None;
    };
    let [Argument::StringLiteral(message)] = new.arguments.as_slice() else {
        return None;
    };
    if !matches!(&new.callee, Expression::Identifier(class) if class.name == "Error")
        || message.value.is_empty()
        || message.value.contains(['\r', '\n', '\\'])
    {
        return None;
    }
    Some((
        param.name.to_string(),
        format!("[Error: {}]", message.value),
    ))
}

/// For the additional block, array and snapshot cases, require a one-line
/// replacement that removes the equality from the owner's first guard or adds it.
/// The sole throw must belong to that guard, not a later or nested branch.
fn changed_throw_guard(
    owner: &TypeScriptOwner,
    current: &str,
    (line, old): (usize, &str),
) -> Option<ChangedThrow> {
    let source = owner.source_text.as_deref()?;
    let offset = line.checked_sub(owner.source_start_line())?;
    if source.lines().nth(offset)?.trim() != current.trim() {
        return None;
    }
    // Retain the position as well as the spelling. A comparison inside
    // another expression or the throw's message cannot stand for this edit.
    let change = [("<=", "<"), (">=", ">"), ("<", "<="), (">", ">=")]
        .into_iter()
        .find_map(|(before, after)| {
            let column = old.trim().find(before)?;
            (old.trim().replacen(before, after, 1) == current.trim()).then_some(column)
        })?;
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let expression = Parser::new(allocator, source, source_type_for(file))
            .parse_expression()
            .ok()?;
        let (body, params) = match &expression {
            Expression::FunctionExpression(function)
                if !function.r#async && !function.generator =>
            {
                (function.body.as_ref()?, &function.params)
            }
            Expression::ArrowFunctionExpression(arrow) if !arrow.r#async => {
                (&arrow.body, &arrow.params)
            }
            _ => return None,
        };
        let Statement::IfStatement(branch) = body.statements.first()? else {
            return None;
        };
        let test = match &branch.test {
            Expression::BinaryExpression(test) => test,
            Expression::LogicalExpression(join) => {
                let Expression::BinaryExpression(test) = &join.right else {
                    return None;
                };
                test
            }
            _ => return None,
        };
        let operator = branch.span.start as usize + change;
        if !source
            .get(test.left.span().end as usize..operator)?
            .trim()
            .is_empty()
            || operator >= test.right.span().start as usize
        {
            return None;
        }
        if params.rest.is_some()
            || params.items.iter().any(|item| {
                item.initializer.is_some()
                    || !matches!(
                        item.pattern,
                        oxc_ast::ast::BindingPattern::BindingIdentifier(_)
                    )
            })
            || branch.alternate.is_some()
            || source[..branch.span.start as usize].matches('\n').count() != offset
            || !matches!(
                test.operator,
                oxc_ast::ast::BinaryOperator::LessThan
                    | oxc_ast::ast::BinaryOperator::LessEqualThan
                    | oxc_ast::ast::BinaryOperator::GreaterThan
                    | oxc_ast::ast::BinaryOperator::GreaterEqualThan
            )
            || !(matches!(test.left, Expression::NumericLiteral(_))
                || matches!(test.right, Expression::NumericLiteral(_)))
        {
            return None;
        }
        let statement = match &branch.consequent {
            Statement::BlockStatement(block) if block.body.len() == 1 => block.body.first()?,
            other => other,
        };
        let Statement::ThrowStatement(throw) = statement else {
            return None;
        };
        let class = match &throw.argument {
            Expression::NewExpression(new) => match &new.callee {
                Expression::Identifier(name) => Some(name.name.to_string()),
                _ => None,
            },
            _ => None,
        };
        let message = literal_error_message(&throw.argument);
        let mut bound = params
            .items
            .iter()
            .filter_map(|item| bound_name(&item.pattern))
            .collect::<Vec<_>>();
        let rest_may_throw = !body
            .statements
            .iter()
            .skip(1)
            .all(|statement| is_plain_statement(statement, &mut bound));
        let rest = source.get(branch.span.end as usize..)?;
        let rest_calls = rest.contains('`') || {
            let code = ts_mask_literals_and_comments(rest);
            code.contains('(') || code.split(|c| !is_identifier_char(c)).any(|w| w == "new")
        };
        let integer_snapshot = match &branch.test {
            Expression::LogicalExpression(join) => {
                Some(integer_error_snapshot(join, &throw.argument, source)?)
            }
            _ => None,
        };
        Some(ChangedThrow {
            class,
            message,
            rest_may_throw,
            rest_calls,
            integer_snapshot,
        })
    })
    .ok()
    .flatten()
    .map(|mut change| {
        let message_is_known = change
            .class
            .as_deref()
            .is_some_and(|name| is_unbound_builtin_error(owner, name));
        change.message = change.message.filter(|_| message_is_known);
        change
    })
}

fn bound_name<'s>(pattern: &'s oxc_ast::ast::BindingPattern<'_>) -> Option<&'s str> {
    match pattern {
        oxc_ast::ast::BindingPattern::BindingIdentifier(name) => Some(name.name.as_str()),
        _ => None,
    }
}

/// A statement that cannot throw for number and string arguments: a `return`,
/// a declaration of one name or an `if`, over plain values only.
fn is_plain_statement<'s>(statement: &'s Statement<'_>, bound: &mut Vec<&'s str>) -> bool {
    match statement {
        Statement::ReturnStatement(result) => result
            .argument
            .as_ref()
            .is_none_or(|value| is_plain_value(value, bound)),
        Statement::VariableDeclaration(declaration) => {
            declaration.declarations.iter().all(|declared| {
                let plain = declared
                    .init
                    .as_ref()
                    .is_some_and(|value| is_plain_value(value, bound));
                match bound_name(&declared.id) {
                    Some(name) if plain => {
                        bound.push(name);
                        true
                    }
                    _ => false,
                }
            })
        }
        Statement::BlockStatement(block) => {
            let outer = bound.len();
            let plain = block
                .body
                .iter()
                .all(|statement| is_plain_statement(statement, bound));
            bound.truncate(outer);
            plain
        }
        Statement::IfStatement(branch) => {
            is_plain_value(&branch.test, bound)
                && is_plain_statement(&branch.consequent, bound)
                && branch
                    .alternate
                    .as_ref()
                    .is_none_or(|other| is_plain_statement(other, bound))
        }
        _ => false,
    }
}

/// Literals, names the owner bound before, and operators on them. A call, a
/// member, a spread, `in`, `instanceof` and a name from elsewhere may throw.
fn is_plain_value(value: &Expression<'_>, bound: &[&str]) -> bool {
    use oxc_ast::ast::BinaryOperator;
    match value {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::Identifier(name) => {
            name.name == "undefined" || bound.contains(&name.name.as_str())
        }
        Expression::TemplateLiteral(text) => text
            .expressions
            .iter()
            .all(|value| is_plain_value(value, bound)),
        Expression::ParenthesizedExpression(inner) => is_plain_value(&inner.expression, bound),
        Expression::UnaryExpression(unary) => {
            unary.operator != oxc_ast::ast::UnaryOperator::Delete
                && is_plain_value(&unary.argument, bound)
        }
        Expression::BinaryExpression(binary) => {
            !matches!(
                binary.operator,
                BinaryOperator::In | BinaryOperator::Instanceof
            ) && is_plain_value(&binary.left, bound)
                && is_plain_value(&binary.right, bound)
        }
        Expression::LogicalExpression(join) => {
            is_plain_value(&join.left, bound) && is_plain_value(&join.right, bound)
        }
        Expression::ConditionalExpression(choice) => {
            is_plain_value(&choice.test, bound)
                && is_plain_value(&choice.consequent, bound)
                && is_plain_value(&choice.alternate, bound)
        }
        _ => false,
    }
}

/// Whether an inline snapshot holds exactly `expected`.
fn inline_snapshot_is(assertion: &TypeScriptAssertion, expected: &str) -> bool {
    throw_snapshot(assertion)
        && assertion.matcher == "toThrowErrorMatchingInlineSnapshot"
        && assertion
            .expected_value_or_variant
            .as_deref()
            .is_some_and(|literal| {
                ['\'', '"', '`'].into_iter().any(|quote| {
                    literal
                        .strip_prefix(quote)
                        .and_then(|text| text.strip_suffix(quote))
                        == Some(expected)
                })
            })
}

fn is_builtin_error_name(name: &str) -> bool {
    matches!(
        name,
        "Error" | "RangeError" | "TypeError" | "SyntaxError" | "ReferenceError" | "URIError"
    )
}

fn is_unbound_builtin_error(owner: &TypeScriptOwner, name: &str) -> bool {
    is_builtin_error_name(name)
        && !owner.params.iter().any(|param| param == name)
        && !owner.imports.iter().any(|import| import.local == name)
}

fn literal_error_message(thrown: &Expression<'_>) -> Option<String> {
    let Expression::NewExpression(new) = thrown else {
        return None;
    };
    match new.arguments.first()? {
        Argument::StringLiteral(message) => Some(message.value.to_string()),
        Argument::TemplateLiteral(text) if text.expressions.is_empty() => {
            Some(text.quasis.first()?.value.cooked.as_ref()?.to_string())
        }
        _ => None,
    }
}

/// The call of a callback body: `f(0)`, `{ f(0); }` or `{ return f(0); }`.
/// Anything more in the block is no single call, which `literal_call` refuses.
fn callback_call(body: &str) -> &str {
    let Some(inner) = body
        .strip_prefix('{')
        .and_then(|inner| inner.strip_suffix('}'))
    else {
        return body;
    };
    let inner = inner.trim();
    let inner = inner.strip_suffix(';').unwrap_or(inner);
    inner.strip_prefix("return ").unwrap_or(inner).trim()
}

/// Read the complete list, including arguments after a spread. A dynamic
/// neighbor could itself throw before the owner runs.
fn literal_call(file: &Path, text: &str) -> bool {
    parse_on_worker(file, text, |file, text, allocator| {
        let Ok(Expression::CallExpression(call)) =
            Parser::new(allocator, text, source_type_for(file)).parse_expression()
        else {
            return false;
        };
        call.arguments
            .iter()
            .all(|arg| is_scalar_literal_argument(arg) || is_literal_array_argument(arg))
    })
    .unwrap_or(false)
}

fn throw_snapshot(assertion: &TypeScriptAssertion) -> bool {
    matches!(
        assertion.matcher.as_str(),
        "toThrowErrorMatchingSnapshot" | "toThrowErrorMatchingInlineSnapshot"
    ) && assertion.oracle_kind == OracleKind::BroadError
}

/// Throw assertions on a literal call to the owner, where the changed line is
/// a guarded `throw` and the owner has no other `throw`.
pub(crate) fn ts_throw_boundary_pin_facts(
    probe_family: &ProbeFamily,
    line_text: &str,
    replacement: Option<(usize, &str)>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> PinFacts {
    let mut facts = PinFacts::default();
    if !matches!(probe_family, ProbeFamily::Predicate)
        || !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
        || !owner
            .source_text
            .as_deref()
            .is_some_and(owner_has_single_throw)
    {
        return facts;
    }
    let changed = replacement.and_then(|edit| changed_throw_guard(owner, line_text, edit));
    let expanded = changed.is_some();
    let rest_may_throw = changed.as_ref().is_some_and(|guard| guard.rest_may_throw);
    let rest_calls = changed.as_ref().is_some_and(|guard| guard.rest_calls);
    let (thrown_class, thrown_message, integer_snapshot) = match changed {
        Some(guard) => (guard.class, guard.message, guard.integer_snapshot),
        None => match guarded_throw_class(line_text) {
            Some(class) => (class, None, None),
            None => return facts,
        },
    };
    let boundary = if let Some((param, _)) = &integer_snapshot {
        if owner
            .params
            .iter()
            .any(|p| matches!(p.as_str(), "Number" | "Error"))
            || owner
                .imports
                .iter()
                .any(|i| matches!(i.local.as_str(), "Number" | "Error"))
        {
            return facts;
        }
        owner
            .params
            .iter()
            .position(|p| p == param)
            .map(|index| (index, "0".to_owned()))
    } else {
        guard_boundary(line_text, owner)
    };
    let Some((boundary_index, boundary_value)) = boundary else {
        return facts;
    };
    let thrown_snapshot = thrown_class
        .as_deref()
        .zip(thrown_message.as_deref())
        .map(|(class, message)| format!("[{class}: {message}]"));
    let pins = |assertion: &TypeScriptAssertion| {
        if let Some((_, expected)) = &integer_snapshot {
            return inline_snapshot_is(assertion, expected);
        }
        // An inline snapshot of another error matches neither version.
        let inline = assertion.matcher == "toThrowErrorMatchingInlineSnapshot";
        let snapshot = match thrown_snapshot.as_deref().filter(|_| inline) {
            Some(expected) => inline_snapshot_is(assertion, expected),
            None => expanded && !rest_may_throw && throw_snapshot(assertion),
        };
        snapshot
            || THROW_MATCHERS.contains(&assertion.matcher.as_str())
                && match (&assertion.error_payload, assertion.argument_count) {
                    (None, 0) => !rest_may_throw,
                    // The class the guard throws, written as a bare identifier.
                    (Some(payload), 1)
                        if payload.kind == TypeScriptErrorPayloadKind::ThrowsLiteral =>
                    {
                        super::error_payload_guard::string_literal_value(&payload.expected)
                            .zip(thrown_message.as_deref())
                            .is_some_and(|(expected, message)| {
                                !expected.is_empty() && message.contains(&expected)
                            })
                    }
                    (Some(payload), 1) => {
                        matches!(
                            payload.kind,
                            TypeScriptErrorPayloadKind::ThrowsClass
                                | TypeScriptErrorPayloadKind::RejectsThrowClass
                        ) && thrown_class.as_deref() == Some(payload.expected.as_str())
                            && !(rest_may_throw
                                && is_builtin_error_name(&payload.expected)
                                && (rest_calls
                                    || matches!(
                                        payload.expected.as_str(),
                                        "Error" | "TypeError" | "ReferenceError"
                                    )))
                    }
                    _ => false,
                }
    };
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        if integer_snapshot.is_some()
            && !test.imports_in_file.iter().any(|import| {
                import.source == "vitest"
                    && import.local == "expect"
                    && import.imported.as_deref() == Some("expect")
            })
        {
            continue;
        }
        if local_identifier_declared_in_test_body(&test.body_text, &owner.name) {
            continue;
        }
        // A negated check anywhere in the test leaves the whole test
        // uncredited.
        let compact_body: String = ts_mask_literals_and_comments(&test.body_text)
            .split_whitespace()
            .collect();
        if compact_body.contains(".not.")
            || (expanded
                && (compact_body.contains(".resolves.") || compact_body.contains(".rejects.")))
        {
            continue;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        let bare_is_owner = test.imports_in_file.iter().any(|import| {
            !import.namespace
                && import.local == owner.name
                && import.imported.as_deref() == Some(owner.name.as_str())
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        });
        let aliases = import_alias_owner_locals(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        for assertion in test.assertions.iter().filter(|a| pins(a)) {
            let Some(observed) = assertion.observed_expression.as_deref() else {
                continue;
            };
            // `() => f(0)`, or `() => { f(0); }` for a read replacement; an
            // async callback is left out.
            let observed = observed.trim();
            let call_text = match observed.strip_prefix("()") {
                Some(rest) => match rest.trim_start().strip_prefix("=>") {
                    Some(body) if expanded => callback_call(body.trim()),
                    Some(body) => body.trim(),
                    None => continue,
                },
                // `expect(f(0)).rejects.toThrow()`: no callback.
                None if !expanded && observed_always_rejects(&test.body_text, observed) => observed,
                None => continue,
            };
            let mut call = assertion.clone();
            call.observed_expression = Some(call_text.to_string());
            // Every argument is a literal and the one the guard
            // compares equals the boundary literal: a throw test at another
            // input is not the check for this change.
            let at_boundary =
                ts_observed_owner_call_arguments(test, &call, &names, owner, &receivers)
                    .is_some_and(|arguments| {
                        (if expanded {
                            literal_call(&test.file, call_text)
                        } else {
                            arguments
                                .iter()
                                .all(|argument| is_scalar_literal(argument.trim()))
                        }) && arguments.get(boundary_index).is_some_and(|argument| {
                            numeric_literal_value(argument.trim()).as_deref()
                                == Some(boundary_value.as_str())
                        })
                    });
            if at_boundary
                && observes_imported_owner_result(
                    test,
                    &call,
                    owner,
                    &receivers,
                    bare_is_owner,
                    &aliases,
                )
            {
                facts.credit(&test.file, assertion);
            }
        }
    }
    facts
}
