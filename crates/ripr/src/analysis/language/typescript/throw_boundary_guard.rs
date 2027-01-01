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

mod plain_code;

use plain_code::{Kind, Module, Rest, argument_is, read_rest};

/// Matchers that assert only that the call throws (or rejects).
const THROW_MATCHERS: [&str; 2] = ["toThrow", "toThrowError"];

mod advice;
pub(crate) use advice::ts_boundary_throw_argument;

fn is_identifier_char(c: char) -> bool {
    crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')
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
    let masked = super::classifier::ts_mask_keeping_byte_offsets(line_text);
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
    let masked = super::classifier::ts_mask_keeping_byte_offsets(line_text);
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
    /// The owner's file, when the code after the guard mentions a function or
    /// an object of that file which may throw.
    beside: Option<String>,
    /// The code after the guard mentions such a value, or the file is unread.
    file_may_throw: bool,
    /// On the version where the boundary input passes the guard, the code after
    /// it runs and may throw as well, such as `new Array(n - 101)`. A check
    /// counts only when it would refuse whatever that code can throw.
    rest: Rest,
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
    workspace_root: Option<&Path>,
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
    let module =
        workspace_root.and_then(|root| super::classifier::owner_module_source(owner, root));
    let owner_name = owner.name.clone();
    let owner_line = owner.start_line;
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
        let compared = [&test.left, &test.right]
            .into_iter()
            .find_map(|side| match side {
                Expression::Identifier(name) => Some(name.name.as_str()),
                _ => None,
            });
        // The names of the file decide what a call or a constant there means.
        let program = module.as_deref().and_then(|text| {
            nesting_over_budget(text, true)
                .is_none()
                .then(|| Parser::new(allocator, text, source_type_for(file)).parse())
                .filter(|parsed| !parsed.panicked && parsed.errors.is_empty())
                .map(|parsed| (text, parsed.program))
        });
        let names = program
            .as_ref()
            .and_then(|(text, program)| Module::read(&program.body, text, &owner_name, owner_line));
        // The test passes the guard's own limit at the boundary.
        let small = [&test.left, &test.right].into_iter().any(|side| {
            matches!(side, Expression::NumericLiteral(limit)
                    if plain_code::is_small_number(limit.value))
        });
        let rest = read_rest(
            params,
            compared,
            compared.filter(|_| small),
            body.statements.get(1..).unwrap_or_default(),
            names.as_ref(),
        );
        let after = source.get(branch.span.end as usize..)?;
        let file_may_throw = names
            .as_ref()
            .is_none_or(|names| names.may_throw_from(after));
        let integer_snapshot = match &branch.test {
            Expression::LogicalExpression(join) => {
                Some(integer_error_snapshot(join, &throw.argument, source)?)
            }
            _ => None,
        };
        Some(ChangedThrow {
            class,
            message,
            beside: file_may_throw.then(|| module.clone()).flatten(),
            file_may_throw,
            rest,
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
/// neighbor could itself throw before the owner runs. Each argument also has
/// the kind that `kinds` names for its position.
fn literal_call(file: &Path, text: &str, kinds: &[Kind]) -> bool {
    let kinds = kinds.to_vec();
    parse_on_worker(file, text, move |file, text, allocator| {
        let Ok(Expression::CallExpression(call)) =
            Parser::new(allocator, text, source_type_for(file)).parse_expression()
        else {
            return false;
        };
        call.arguments
            .iter()
            .all(|arg| is_scalar_literal_argument(arg) || is_literal_array_argument(arg))
            && kinds
                .iter()
                .enumerate()
                .all(|(index, kind)| argument_is(call.arguments.get(index), *kind))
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
    let changed =
        replacement.and_then(|edit| changed_throw_guard(owner, line_text, edit, workspace_root));
    let expanded = changed.is_some();
    let beside = changed.as_ref().and_then(|guard| guard.beside.clone());
    let named_once = |text: &str| {
        beside
            .as_deref()
            .is_none_or(|file| file.matches(text).nth(1).is_none())
    };
    let file_may_throw = changed.as_ref().is_some_and(|guard| guard.file_may_throw);
    let (thrown_class, thrown_message, integer_snapshot, rest) = match changed {
        Some(guard) => (
            guard.class,
            guard.message,
            guard.integer_snapshot,
            guard.rest,
        ),
        None => match guarded_throw_class(line_text) {
            Some(class) => (class, None, None, Rest::unread()),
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
    // `None` for an assertion that does not tell the two versions apart, else
    // the kinds the arguments need for it to do so.
    let none_needed: &[Kind] = &[];
    let plain = rest.plain.as_deref();
    let named_errors = rest.named_errors.as_deref();
    // A check of a built-in class that no `TypeError` or `ReferenceError`
    // matches also holds over code that can throw only those.
    let apart_from = |class: &str| {
        plain.or(rest
            .type_errors
            .as_deref()
            .filter(|_| !matches!(class, "Error" | "TypeError" | "ReferenceError")))
    };
    let pins = |assertion: &TypeScriptAssertion| -> Option<&[Kind]> {
        if let Some((_, expected)) = &integer_snapshot {
            return inline_snapshot_is(assertion, expected).then_some(none_needed);
        }
        // An inline snapshot of another error matches neither version.
        let inline = assertion.matcher == "toThrowErrorMatchingInlineSnapshot";
        match thrown_snapshot.as_deref().filter(|_| inline) {
            Some(expected) => {
                if !(inline_snapshot_is(assertion, expected)
                    && thrown_message.as_deref().is_some_and(named_once))
                {
                    return None;
                }
                return match thrown_class.as_deref() {
                    // No built-in operation throws a plain `Error`.
                    Some("Error") if !file_may_throw => Some(none_needed),
                    Some("Error") | None => named_errors,
                    Some(class) => named_errors.or(apart_from(class)),
                };
            }
            None if expanded && throw_snapshot(assertion) => return plain,
            None => {}
        }
        if !THROW_MATCHERS.contains(&assertion.matcher.as_str()) {
            return None;
        }
        match (&assertion.error_payload, assertion.argument_count) {
            (None, 0) => plain,
            // A built-in error can hold any text, its input's included.
            (Some(payload), 1) if payload.kind == TypeScriptErrorPayloadKind::ThrowsLiteral => {
                super::error_payload_guard::string_literal_value(&payload.expected)
                    .zip(thrown_message.as_deref())
                    .filter(|(expected, message)| {
                        !expected.is_empty()
                            && message.contains(expected.as_str())
                            && named_once(expected)
                    })
                    .and(named_errors)
            }
            // The class the guard throws, written as a bare identifier.
            (Some(payload), 1)
                if matches!(
                    payload.kind,
                    TypeScriptErrorPayloadKind::ThrowsClass
                        | TypeScriptErrorPayloadKind::RejectsThrowClass
                ) && thrown_class.as_deref() == Some(payload.expected.as_str()) =>
            {
                if is_builtin_error_name(&payload.expected) {
                    apart_from(&payload.expected)
                } else if file_may_throw {
                    // A thrower of this file may raise the same class.
                    plain
                } else {
                    // No built-in operation throws a class of the project.
                    Some(none_needed)
                }
            }
            _ => None,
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
        for assertion in &test.assertions {
            let Some(kinds) = pins(assertion) else {
                continue;
            };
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
                            literal_call(&test.file, call_text, kinds)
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
