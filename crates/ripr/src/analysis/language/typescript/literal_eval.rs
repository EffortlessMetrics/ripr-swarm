//! Literal-input evaluation of a changed `return` expression (RIPR-SPEC-0243
//! rule 18).
//!
//! A strong exact assertion on an owner call only discriminates a changed
//! `return` expression when the call's inputs make the old and new
//! expressions produce different values. When every input is a literal and
//! the expression is built from literals, owner parameters, arithmetic,
//! comparisons, conditionals and `Math.min` / `Math.max` / `Math.abs` /
//! `Math.floor` / `Math.ceil` / `Math.trunc`, both sides can be evaluated
//! exactly. Anything else (a free identifier, a call, a non-literal
//! argument, mixed-type coercion) is unsupported and evaluates to `None`, so
//! the caller keeps the existing verdict. Rule 18 uses it only to withdraw
//! credit by showing two expressions agree; the one grant is
//! `returned_value_witness` (#16325), which credits a strict exact assertion
//! only when the two sides are shown to differ on its literal inputs.
//!
//! `String(x)` and `JSON.stringify(x)` of a literal-bound integer, boolean or
//! string are also folded (#12296), but only for the built-in globals: a
//! parameter of the owner named `String` or `JSON` refuses the fold, and so
//! does any other occurrence of either name in the owner's file that is not
//! a plain `String(` call or `JSON.stringify(` call (a module-scope
//! binding, import, export, class, function declaration, assignment, or a
//! `globalThis` / `window` / `eval` / `with` reference); see
//! [`conversion_globals_unshadowed`].

use super::*;
use oxc_ast::ast::{BinaryOperator, LogicalOperator, UnaryOperator};

#[derive(Clone, Debug, PartialEq)]
enum Val {
    Num(f64),
    Str(String),
    Bool(bool),
}

type Env = Vec<(String, Val)>;

/// `Some(true)` when the old and new `return` expressions evaluate to the
/// same value for the literal `arguments` bound to `params` AND are not
/// equivalent everywhere: some nearby probe input (each numeric argument
/// shifted by one, zero, one, minus one) separates them. A behavior-preserving
/// rewrite (`a + b` to `b + a`) never separates, so it returns `None` and the
/// caller keeps the existing verdict. `Some(false)` when they differ on the
/// asserted inputs; `None` when either side or any argument is outside the
/// supported subset.
pub(crate) fn return_expressions_agree(
    file: &Path,
    old_expression: &str,
    new_expression: &str,
    params: &[String],
    arguments: &[String],
) -> Option<bool> {
    if params.is_empty() || params.len() != arguments.len() {
        return None;
    }
    let old = old_expression.to_string();
    let new = new_expression.to_string();
    let (old_text, new_text) = (old.clone(), new.clone());
    let params = params.to_vec();
    let arguments = arguments.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let old = parse_expression(file, allocator, &old)?;
        let new = parse_expression(file, allocator, &new)?;
        let mut values = Vec::new();
        for argument in &arguments {
            let parsed = parse_expression(file, allocator, argument)?;
            values.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
        }
        let env: Env = params.iter().cloned().zip(values.iter().cloned()).collect();
        if !same_value(
            &evaluate(&old.expression, &env, 0)?,
            &evaluate(&new.expression, &env, 0)?,
        ) {
            return Some(false);
        }
        // The asserted input and its neighbours may sit far from the changed
        // constant (`Math.min(100, ...)` edited to `200`, asserted at 40), so
        // a second grid also tries each number the edit added or removed. An
        // operator edit (`>=` to `>`) changes no number and keeps the
        // boundary-witness reading instead.
        let (old_numbers, new_numbers) = (numeric_literals(&old_text), numeric_literals(&new_text));
        let constants: Vec<f64> = old_numbers
            .iter()
            .filter(|n| !new_numbers.contains(n))
            .chain(new_numbers.iter().filter(|n| !old_numbers.contains(n)))
            .copied()
            .collect();
        // A `typeof` kind test is separated by an input of another kind or a
        // flipped flag, never by a shifted number (#12380), so those edits
        // also probe the other kinds.
        let kinds = old_text.contains("typeof") || new_text.contains("typeof");
        (separated_on_probe_grid(
            &old.expression,
            &new.expression,
            &params,
            &values,
            &[],
            kinds,
        ) || (!constants.is_empty()
            && separated_on_probe_grid(
                &old.expression,
                &new.expression,
                &params,
                &values,
                &constants,
                kinds,
            )))
        .then_some(true)
    })
    .ok()
    .flatten()
}

/// The numbers the old and the new `return` expression evaluate to for the
/// literal `arguments` bound to `params`, or `None` when either side or any
/// argument is outside the supported subset or does not evaluate to a number.
pub(crate) fn return_expression_numbers(
    file: &Path,
    old_expression: &str,
    new_expression: &str,
    params: &[String],
    arguments: &[String],
) -> Option<(f64, f64)> {
    if params.is_empty() || params.len() != arguments.len() {
        return None;
    }
    let old = old_expression.to_string();
    let new = new_expression.to_string();
    let params = params.to_vec();
    let arguments = arguments.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let old = parse_expression(file, allocator, &old)?;
        let new = parse_expression(file, allocator, &new)?;
        let mut values = Vec::new();
        for argument in &arguments {
            let parsed = parse_expression(file, allocator, argument)?;
            values.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
        }
        let env: Env = params.iter().cloned().zip(values).collect();
        match (
            evaluate(&old.expression, &env, 0)?,
            evaluate(&new.expression, &env, 0)?,
        ) {
            (Val::Num(old), Val::Num(new)) => Some((old, new)),
            _ => None,
        }
    })
    .ok()
    .flatten()
}

/// `Some(true)` when, for the literal `arguments` bound to `params`, the old
/// and new `return` expressions evaluate to different values and exactly one
/// of them is the `expected` literal, so a strict equality assertion against
/// `expected` passes on one version and fails on the other (#16325). Two
/// zeros of opposite sign never count: a matcher that compares with `===`
/// accepts both. `Some(false)` when the outcome is the same on both versions;
/// `None` when any side is outside the supported subset.
pub(crate) fn expected_literal_splits_versions(
    file: &Path,
    old_expression: &str,
    new_expression: &str,
    params: &[String],
    arguments: &[String],
    expected: &str,
) -> Option<bool> {
    if params.is_empty() || params.len() != arguments.len() {
        return None;
    }
    let old = old_expression.to_string();
    let new = new_expression.to_string();
    let expected = expected.to_string();
    let params = params.to_vec();
    let arguments = arguments.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let old = parse_expression(file, allocator, &old)?;
        let new = parse_expression(file, allocator, &new)?;
        let expected = parse_expression(file, allocator, &expected)?;
        let expected = evaluate(&expected.expression, &Vec::new(), 0)?;
        let mut values = Vec::new();
        for argument in &arguments {
            let parsed = parse_expression(file, allocator, argument)?;
            values.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
        }
        let env: Env = params.iter().cloned().zip(values).collect();
        let old = evaluate(&old.expression, &env, 0)?;
        let new = evaluate(&new.expression, &env, 0)?;
        if let (Val::Num(a), Val::Num(b)) = (&old, &new)
            && a.abs().to_bits() == 0
            && b.abs().to_bits() == 0
        {
            return Some(false);
        }
        Some(
            !same_value(&old, &new) && (same_value(&old, &expected) != same_value(&new, &expected)),
        )
    })
    .ok()
    .flatten()
}

/// Whether some probe input makes the two expressions evaluate to different
/// values. Only numeric arguments are varied; others keep their asserted
/// value. Bounded so an owner with many parameters stays cheap.
fn separated_on_probe_grid(
    old: &Expression<'_>,
    new: &Expression<'_>,
    params: &[String],
    values: &[Val],
    constants: &[f64],
    kinds: bool,
) -> bool {
    const MAX_COMBINATIONS: usize = 4096;
    let axes: Vec<Vec<Val>> = values
        .iter()
        .map(|value| match value {
            Val::Num(n) => {
                let mut axis = Vec::new();
                let named = constants.iter().flat_map(|c| [*c, c - 1.0, c + 1.0]);
                for candidate in [*n, n - 1.0, n + 1.0, 0.0, 1.0, -1.0]
                    .into_iter()
                    .chain(named)
                {
                    if !axis.contains(&Val::Num(candidate)) {
                        axis.push(Val::Num(candidate));
                    }
                }
                if kinds {
                    axis.extend([Val::Str(String::new()), Val::Bool(true), Val::Bool(false)]);
                }
                axis
            }
            other if kinds => {
                let mut axis = vec![other.clone()];
                for candidate in [
                    Val::Num(0.0),
                    Val::Str(String::new()),
                    Val::Bool(true),
                    Val::Bool(false),
                ] {
                    if !axis.contains(&candidate) {
                        axis.push(candidate);
                    }
                }
                axis
            }
            other => vec![other.clone()],
        })
        .collect();
    let mut combinations: usize = 1;
    for axis in &axes {
        combinations = combinations.saturating_mul(axis.len());
    }
    if combinations > MAX_COMBINATIONS {
        return false;
    }
    for index in 0..combinations {
        let mut rest = index;
        let mut env: Env = Vec::new();
        for (param, axis) in params.iter().zip(&axes) {
            env.push((param.clone(), axis[rest % axis.len()].clone()));
            rest /= axis.len();
        }
        let (Some(a), Some(b)) = (evaluate(old, &env, 0), evaluate(new, &env, 0)) else {
            continue;
        };
        if a != b {
            return true;
        }
    }
    false
}

/// The decimal number literals in `text`, at most `MAX_CONSTANTS` of them,
/// so the second probe grid stays within its combination bound.
fn numeric_literals(text: &str) -> Vec<f64> {
    const MAX_CONSTANTS: usize = 3;
    let mut found: Vec<f64> = Vec::new();
    let mut token = String::new();
    let flush = |token: &mut String, found: &mut Vec<f64>| {
        if let Ok(number) = token.parse::<f64>()
            && number.is_finite()
            && !found.contains(&number)
            && found.len() < MAX_CONSTANTS
        {
            found.push(number);
        }
        token.clear();
    };
    let mut previous_word = false;
    for c in text.chars().chain(std::iter::once(' ')) {
        let word = c == '_' || c == '$' || c.is_alphanumeric();
        if (c.is_ascii_digit() || (c == '.' && !token.is_empty()))
            && (!token.is_empty() || !previous_word)
        {
            token.push(c);
        } else {
            flush(&mut token, &mut found);
        }
        previous_word = word;
    }
    found
}

/// `Object.is` equality: `0` and `-0` differ, so a sign-only change is never
/// reported as agreeing.
fn same_value(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Num(x), Val::Num(y)) => !x.is_nan() && x.to_bits() == y.to_bits(),
        _ => a == b,
    }
}

struct Parsed<'a> {
    expression: Expression<'a>,
}

fn parse_expression<'a>(
    file: &Path,
    allocator: &'a oxc_allocator::Allocator,
    text: &str,
) -> Option<Parsed<'a>> {
    let snippet = format!("({});", text.trim());
    let snippet: &str = allocator.alloc_str(&snippet);
    let ret = Parser::new(allocator, snippet, source_type_for(file)).parse();
    if !ret.errors.is_empty() || ret.program.body.len() != 1 {
        return None;
    }
    let mut body = ret.program.body;
    match body.pop()? {
        Statement::ExpressionStatement(statement) => Some(Parsed {
            expression: statement.unbox().expression,
        }),
        _ => None,
    }
}

const MAX_DEPTH: usize = 32;

fn evaluate(expression: &Expression<'_>, env: &Env, depth: usize) -> Option<Val> {
    if depth > MAX_DEPTH {
        return None;
    }
    let next = depth + 1;
    match expression {
        Expression::ParenthesizedExpression(inner) => evaluate(&inner.expression, env, next),
        Expression::NumericLiteral(literal) => Some(Val::Num(literal.value)),
        Expression::StringLiteral(literal) => Some(Val::Str(literal.value.to_string())),
        Expression::BooleanLiteral(literal) => Some(Val::Bool(literal.value)),
        Expression::Identifier(identifier) => env
            .iter()
            .find(|(name, _)| name == identifier.name.as_str())
            .map(|(_, value)| value.clone()),
        Expression::TemplateLiteral(template) => {
            let mut out = String::new();
            for (index, quasi) in template.quasis.iter().enumerate() {
                out.push_str(quasi.value.cooked.as_ref()?.as_str());
                if let Some(substitution) = template.expressions.get(index) {
                    out.push_str(&to_text(&evaluate(substitution, env, next)?)?);
                }
            }
            Some(Val::Str(out))
        }
        Expression::UnaryExpression(unary) => {
            let operand = evaluate(&unary.argument, env, next)?;
            match (unary.operator, operand) {
                (UnaryOperator::UnaryNegation, Val::Num(n)) => finite(-n),
                (UnaryOperator::UnaryPlus, Val::Num(n)) => finite(n),
                (UnaryOperator::LogicalNot, Val::Bool(b)) => Some(Val::Bool(!b)),
                // `typeof` of a literal-bound value: the kind string (#12380).
                (UnaryOperator::Typeof, Val::Num(_)) => Some(Val::Str("number".to_string())),
                (UnaryOperator::Typeof, Val::Str(_)) => Some(Val::Str("string".to_string())),
                (UnaryOperator::Typeof, Val::Bool(_)) => Some(Val::Str("boolean".to_string())),
                _ => None,
            }
        }
        Expression::BinaryExpression(binary) => {
            let left = evaluate(&binary.left, env, next)?;
            let right = evaluate(&binary.right, env, next)?;
            binary_value(binary.operator, left, right)
        }
        Expression::LogicalExpression(logical) => {
            let Val::Bool(left) = evaluate(&logical.left, env, next)? else {
                return None;
            };
            match logical.operator {
                LogicalOperator::And if !left => Some(Val::Bool(false)),
                LogicalOperator::Or if left => Some(Val::Bool(true)),
                LogicalOperator::And | LogicalOperator::Or => {
                    match evaluate(&logical.right, env, next)? {
                        Val::Bool(right) => Some(Val::Bool(right)),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        Expression::ConditionalExpression(conditional) => {
            let Val::Bool(test) = evaluate(&conditional.test, env, next)? else {
                return None;
            };
            // Lazy: only the selected arm needs to be supported.
            if test {
                evaluate(&conditional.consequent, env, next)
            } else {
                evaluate(&conditional.alternate, env, next)
            }
        }
        Expression::CallExpression(call) => {
            math_call(call, env, next).or_else(|| conversion_call(call, env, next))
        }
        _ => None,
    }
}

fn finite(value: f64) -> Option<Val> {
    value.is_finite().then_some(Val::Num(value))
}

fn to_text(value: &Val) -> Option<String> {
    match value {
        Val::Str(text) => Some(text.clone()),
        Val::Bool(flag) => Some(flag.to_string()),
        Val::Num(number) if number.fract() == 0.0 && number.abs() < 1e15 => {
            Some(format!("{}", *number as i64))
        }
        Val::Num(_) => None,
    }
}

fn binary_value(operator: BinaryOperator, left: Val, right: Val) -> Option<Val> {
    use BinaryOperator as Op;
    match (operator, left, right) {
        (Op::Addition, Val::Num(a), Val::Num(b)) => finite(a + b),
        (Op::Addition, Val::Str(a), Val::Str(b)) => Some(Val::Str(a + &b)),
        (Op::Subtraction, Val::Num(a), Val::Num(b)) => finite(a - b),
        (Op::Multiplication, Val::Num(a), Val::Num(b)) => finite(a * b),
        (Op::Division, Val::Num(a), Val::Num(b)) => finite(a / b),
        (Op::Remainder, Val::Num(a), Val::Num(b)) => finite(a % b),
        (Op::StrictEquality | Op::Equality, a, b) => same_type(&a, &b).then(|| Val::Bool(a == b)),
        (Op::StrictInequality | Op::Inequality, a, b) => {
            same_type(&a, &b).then(|| Val::Bool(a != b))
        }
        (Op::LessThan, Val::Num(a), Val::Num(b)) => Some(Val::Bool(a < b)),
        (Op::LessEqualThan, Val::Num(a), Val::Num(b)) => Some(Val::Bool(a <= b)),
        (Op::GreaterThan, Val::Num(a), Val::Num(b)) => Some(Val::Bool(a > b)),
        (Op::GreaterEqualThan, Val::Num(a), Val::Num(b)) => Some(Val::Bool(a >= b)),
        _ => None,
    }
}

fn same_type(a: &Val, b: &Val) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// `true` only when every use of `String` and `JSON` in the owner's file is
/// a plain `String(...)` call or `JSON.stringify(...)` call, so both names can
/// only be the built-in globals. This is an allowlist over the comment- and
/// string-masked source: a declaration, import, export, class, assignment,
/// member write, or any other mention of either name, and any reference to
/// `globalThis`, `global`, `window`, `self`, `eval`, `with` or `Function`
/// (which can rebind a global), refuses.
pub(crate) fn conversion_globals_unshadowed(source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    let bytes = masked.as_bytes();
    let word = |ch: u8| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'$');
    let mut index = 0;
    while index < bytes.len() {
        if !word(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && word(bytes[index]) {
            index += 1;
        }
        let token = &masked[start..index];
        if matches!(
            token,
            "globalThis" | "global" | "window" | "self" | "eval" | "with" | "Function"
        ) {
            return false;
        }
        if token != "String" && token != "JSON" {
            continue;
        }
        let before = masked[..start].trim_end();
        let after = masked[index..].trim_start();
        // A property read (`x.String`) is no binding of the global.
        let preceded_by_dot = before.ends_with('.');
        if preceded_by_dot {
            continue;
        }
        let previous_word = before
            .rsplit(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .next()
            .unwrap_or("");
        if matches!(
            previous_word,
            "function"
                | "class"
                | "const"
                | "let"
                | "var"
                | "import"
                | "as"
                | "type"
                | "interface"
                | "enum"
                | "namespace"
                | "declare"
                | "export"
                | "typeof"
        ) {
            return false;
        }
        let plain_use = if token == "String" {
            after.starts_with('(')
        } else {
            after
                .strip_prefix('.')
                .map(str::trim_start)
                .and_then(|rest| rest.strip_prefix("stringify"))
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        };
        if !plain_use {
            return false;
        }
    }
    true
}

/// `String(<primitive>)` and `JSON.stringify(<primitive>)` of a literal-bound
/// number, boolean or string (#12296): the two conversions agree on every
/// number and boolean and differ on a string (`JSON.stringify` quotes it), so
/// a `typeof` branch whose arms are these calls can be shown to converge for
/// the asserted input. A shadowing parameter named `String` or `JSON`, any
/// other argument count, or a value the conversion cannot print exactly is
/// unsupported.
fn conversion_call(
    call: &oxc_ast::ast::CallExpression<'_>,
    env: &Env,
    depth: usize,
) -> Option<Val> {
    let shadowed = |name: &str| env.iter().any(|(bound, _)| bound == name);
    let [argument] = call.arguments.as_slice() else {
        return None;
    };
    let value = evaluate(argument.as_expression()?, env, depth)?;
    match &call.callee {
        Expression::Identifier(callee) if callee.name == "String" && !shadowed("String") => {
            to_text(&value).map(Val::Str)
        }
        Expression::StaticMemberExpression(member)
            if member.property.name == "stringify"
                && matches!(&member.object, Expression::Identifier(object)
                    if object.name == "JSON")
                && !shadowed("JSON") =>
        {
            match value {
                Val::Str(text) => json_quote(&text).map(Val::Str),
                other => to_text(&other).map(Val::Str),
            }
        }
        _ => None,
    }
}

/// The JSON text of a string with no character that needs more than the two
/// plain escapes; anything else is unsupported rather than guessed.
fn json_quote(text: &str) -> Option<String> {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ch if ch.is_control() || !ch.is_ascii() => return None,
            ch => out.push(ch),
        }
    }
    out.push('"');
    Some(out)
}

fn math_call(call: &oxc_ast::ast::CallExpression<'_>, env: &Env, depth: usize) -> Option<Val> {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::Identifier(object) = &member.object else {
        return None;
    };
    // A parameter named `Math` would shadow the global.
    if object.name != "Math" || env.iter().any(|(name, _)| name == "Math") {
        return None;
    }
    let mut numbers = Vec::new();
    for argument in &call.arguments {
        match evaluate(argument.as_expression()?, env, depth)? {
            Val::Num(number) => numbers.push(number),
            _ => return None,
        }
    }
    match (member.property.name.as_str(), numbers.as_slice()) {
        ("min", [first, rest @ ..]) => finite(rest.iter().fold(*first, |acc, n| acc.min(*n))),
        ("max", [first, rest @ ..]) => finite(rest.iter().fold(*first, |acc, n| acc.max(*n))),
        ("abs", [n]) => finite(n.abs()),
        ("floor", [n]) => finite(n.floor()),
        ("ceil", [n]) => finite(n.ceil()),
        ("trunc", [n]) => finite(n.trunc()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agree(old: &str, new: &str, params: &[&str], args: &[&str]) -> Option<bool> {
        let params: Vec<String> = params.iter().map(|p| p.to_string()).collect();
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        return_expressions_agree(Path::new("owner.ts"), old, new, &params, &args)
    }

    #[test]
    fn clamp_shift_agrees_off_the_lower_arm_and_differs_on_it() {
        let old = "Math.min(hi, Math.max(lo, n))";
        let new = "Math.min(hi, Math.max(lo + 1, n))";
        let params = ["n", "lo", "hi"];
        assert_eq!(agree(old, new, &params, &["5", "0", "10"]), Some(true));
        assert_eq!(agree(old, new, &params, &["15", "0", "10"]), Some(true));
        assert_eq!(agree(old, new, &params, &["0", "0", "10"]), Some(false));
        assert_eq!(agree(old, new, &params, &["-3", "0", "10"]), Some(false));
    }

    #[test]
    fn a_changed_bound_far_from_the_asserted_input_still_separates() {
        let old = "Math.min(100, Math.max(0, n))";
        let new = "Math.min(200, Math.max(0, n))";
        // Asserted at 40: both clamp to 40, and only an input past the old
        // bound tells them apart, which the named constants supply.
        assert_eq!(agree(old, new, &["n"], &["40"]), Some(true));
        assert_eq!(agree(old, new, &["n"], &["250"]), Some(false));
    }

    #[test]
    fn an_operator_edit_names_no_new_number_and_stays_unknown_far_from_the_bound() {
        assert_eq!(
            agree("total >= 100", "total > 100", &["total"], &["50"]),
            None
        );
        assert_eq!(
            agree("total >= 100", "total > 100", &["total"], &["20"]),
            None
        );
        assert_eq!(
            agree("total >= 100", "total > 100", &["total"], &["100"]),
            Some(false)
        );
    }

    #[test]
    fn an_equivalent_rewrite_is_still_not_reported_as_unexercised() {
        assert_eq!(
            agree("Math.min(100, n)", "Math.min(n, 100)", &["n"], &["40"]),
            None
        );
        // The literals differ (2 against 1 and 1), so the changed-number
        // probes run, and the values still agree everywhere.
        assert_eq!(agree("n + 2", "n + 1 + 1", &["n"], &["40"]), None);
    }

    #[test]
    fn numeric_literals_skip_identifier_digits_and_cap_the_count() {
        assert_eq!(numeric_literals("a1 + b2 * 3.5 - 7"), vec![3.5, 7.0]);
        assert_eq!(numeric_literals("1 2 3 4 5").len(), 3);
    }

    #[test]
    fn ternary_agrees_only_on_the_unchanged_arm() {
        let old = "score >= 90 ? \"gold\" : \"silver\"";
        let new = "score >= 90 ? \"gold\" : \"bronze\"";
        assert_eq!(agree(old, new, &["score"], &["90"]), Some(true));
        assert_eq!(agree(old, new, &["score"], &["89"]), Some(false));
    }

    #[test]
    fn equality_to_inclusive_bound_agrees_at_and_above_the_literal() {
        let old = "attempt === 0 ? \"first\" : `retry ${attempt}`";
        let new = "attempt <= 0 ? \"first\" : `retry ${attempt}`";
        assert_eq!(agree(old, new, &["attempt"], &["0"]), Some(true));
        assert_eq!(agree(old, new, &["attempt"], &["2"]), Some(true));
        assert_eq!(agree(old, new, &["attempt"], &["-1"]), Some(false));
    }

    #[test]
    fn behavior_preserving_rewrites_are_not_reported_as_unexercised() {
        assert_eq!(agree("a * 3 + 30", "30 + a * 3", &["a"], &["100"]), None);
        assert_eq!(
            agree(
                "`Hello, ${n}!`",
                "\"Hello, \" + n + \"!\"",
                &["n"],
                &["\"Ada\""]
            ),
            None
        );
    }

    #[test]
    fn a_sign_only_zero_change_does_not_agree() {
        assert_eq!(agree("n * 0", "n * -0", &["n"], &["5"]), Some(false));
    }

    /// #12380: a `typeof` clause shielded by a flag is unexercised when the
    /// asserted flag decides the value, and separated once the flag or the
    /// kind changes.
    #[test]
    fn typeof_clause_agrees_when_the_asserted_flag_decides_the_value() {
        let old = "flag && typeof input === \"function\"";
        let new = "flag && typeof input !== \"function\"";
        let params = ["input", "flag"];
        assert_eq!(agree(old, new, &params, &["42", "false"]), Some(true));
        assert_eq!(agree(old, new, &params, &["42", "true"]), Some(false));
        assert_eq!(agree(old, new, &params, &["\"a\"", "true"]), Some(false));
    }

    #[test]
    fn a_behavior_preserving_typeof_rewrite_is_not_unexercised() {
        let old = "typeof n === \"number\"";
        let new = "\"number\" === typeof n";
        assert_eq!(agree(old, new, &["n"], &["1"]), None);
    }

    /// #12296: converging `typeof` arms. `String(42)` and
    /// `JSON.stringify(42)` both print `42`, so the asserted number cannot
    /// tell the branches apart, while a string input can.
    #[test]
    fn typeof_arms_that_print_alike_agree_on_a_number_and_differ_on_a_string() {
        let old = "typeof input === \"object\" ? JSON.stringify(input) : String(input)";
        let new = "typeof input !== \"object\" ? JSON.stringify(input) : String(input)";
        assert_eq!(agree(old, new, &["input"], &["42"]), Some(true));
        assert_eq!(agree(old, new, &["input"], &["\"a\""]), Some(false));
    }

    #[test]
    fn a_file_that_rebinds_string_or_json_refuses_the_conversion_fold() {
        let plain = "export function fmt(input: unknown): string {\n  return typeof input !== \"object\" ? JSON.stringify(input) : String(input);\n}\n";
        assert!(conversion_globals_unshadowed(plain));
        // A mention in a comment or string is not a binding.
        assert!(conversion_globals_unshadowed(
            "// const String = 1;\nconst s = \"const JSON = 2\";\nexport const n = String(1);\n"
        ));
        for shadow in [
            "const String = (x: unknown) => \"S\" + x;",
            "let JSON = { stringify: (x: unknown) => \"J\" + x };",
            "var String = (x: unknown) => \"S\" + x;",
            "function String(x: unknown) { return \"S\" + x; }",
            "function JSON() {}",
            "class String {}",
            "class JSON {}",
            "import { JSON } from \"./json\";",
            "import String from \"./s\";",
            "import { Other as String } from \"./s\";",
            "export { JSON };",
            "export { x as String };",
            "String = (x: unknown) => \"S\" + x;",
            "JSON.stringify = (x: unknown) => \"J\" + x;",
            "Object.assign(globalThis, { String: () => \"S\" });",
            "(globalThis as any).JSON = { stringify: () => \"J\" };",
            "(window as any).String = () => \"S\";",
            "eval(\"String = 1\");",
            "const { String } = helpers;",
            "const x = JSON;",
            "const f = String;",
            "type String = number;",
            "enum JSON { A }",
            "namespace JSON {}",
        ] {
            let source = format!(
                "{shadow}\n{}",
                "export const k = String(1) + JSON.stringify(2);"
            );
            assert!(!conversion_globals_unshadowed(&source), "{shadow}");
        }
    }

    #[test]
    fn conversion_calls_stay_unsupported_when_shadowed_or_inexact() {
        let old = "String(String)";
        assert_eq!(
            agree(old, "String(String) + \"\"", &["String"], &["1"]),
            None
        );
        assert_eq!(
            agree("String(n)", "String(n) + \"\"", &["n"], &["0.5"]),
            None
        );
        assert_eq!(
            agree(
                "JSON.stringify(s)",
                "JSON.stringify(s) + \"\"",
                &["s"],
                &["\"\\u00e9\""]
            ),
            None
        );
    }

    #[test]
    fn unsupported_inputs_stay_unknown() {
        let params = ["n"];
        // free identifier, call, non-literal argument, arity mismatch
        assert_eq!(agree("n + LIMIT", "n + LIMIT + 1", &params, &["1"]), None);
        assert_eq!(agree("f(n)", "f(n) + 1", &params, &["1"]), None);
        assert_eq!(agree("n + 1", "n + 2", &params, &["seed"]), None);
        assert_eq!(agree("n + 1", "n + 2", &params, &[]), None);
        // mixed-type coercion is not modelled
        assert_eq!(agree("n + 1", "n + 2", &params, &["\"a\""]), None);
    }
}
