//! RIPR-SPEC-0243 rule 9b (#18871, #19028). Equality pins a projection
//! such as `get(x) > 0` or `Boolean(get(x))` without pinning the value of
//! `get(x)`. Read the same expression through the parser's operands in
//! every assertion library. Leave the original evidence and offsets intact.

use super::*;
use oxc_ast::ast::{
    BinaryOperator, CallExpression, ChainElement, LogicalOperator, PropertyKind, TSType,
    UnaryOperator, VariableDeclarationKind,
};
use oxc_ast_visit::Visit;

enum Projection {
    Truthiness,
    Relational,
    /// A known boolean that can still pin the value. Comparing it with
    /// `false` using `!==` affirms it, unlike excluding one unknown value.
    Preserve,
    /// Joined exact comparisons (`every_clause_pins`). A checked local or a
    /// callback that holds them stays smoke: the readers that withdraw a check passing on
    /// both versions do not look into that local.
    Joined,
}

/// Return the original grade unless the entire comparison checks only
/// a boolean projection. A single exact sibling can discriminate the edit.
pub(crate) fn demote_boolean_projection(
    grade: (OracleKind, OracleStrength),
    observed: Option<&Expression<'_>>,
    expected: Option<&Expression<'_>>,
    statements: &[Statement<'_>],
    matcher: &str,
    resolves: bool,
    source: &str,
) -> (OracleKind, OracleStrength) {
    if grade.0 != OracleKind::ExactValue {
        return grade;
    }
    let Some(actual) = observed else { return grade };
    let actual = if resolves {
        // Only unwrap a direct Promise.resolve. A helper can transform
        // its input arbitrarily before fulfilling the promise.
        promise_value(actual).unwrap_or(actual)
    } else {
        actual
    };
    let structural = matches!(
        matcher,
        "toEqual" | "toStrictEqual" | "deepEqual" | "deepStrictEqual"
    );
    let (actual, expected) = match (
        actual.get_inner_expression(),
        expected.map(Expression::get_inner_expression),
    ) {
        (Expression::ArrayExpression(a), Some(Expression::ArrayExpression(e))) if structural => {
            let ([a], [e]) = (a.elements.as_slice(), e.elements.as_slice()) else {
                return grade;
            };
            let (Some(a), Some(e)) = (a.as_expression(), e.as_expression()) else {
                return grade;
            };
            (a, Some(e))
        }
        (Expression::ObjectExpression(a), Some(Expression::ObjectExpression(e))) if structural => {
            let ([ObjectPropertyKind::ObjectProperty(a)], [ObjectPropertyKind::ObjectProperty(e)]) =
                (a.properties.as_slice(), e.properties.as_slice())
            else {
                return grade;
            };
            let Some(key) = a.key.static_name() else {
                return grade;
            };
            if key == "__proto__"
                || e.key.static_name().as_deref() != Some(key.as_ref())
                || [a, e]
                    .iter()
                    .any(|p| p.computed || p.method || p.kind != PropertyKind::Init)
            {
                return grade;
            }
            (&a.value, Some(&e.value))
        }
        pair => pair,
    };
    let want = match (matcher, expected) {
        ("toBeTrue", None) => Some(true),
        ("toBeFalse", None) => Some(false),
        (_, Some(value)) => fixed_boolean(initializer(value, statements)),
        _ => None,
    };
    let read = initializer(actual, statements);
    let held_in_local = !std::ptr::eq(read, actual);
    match want.and_then(|want| projection(read, want, 0)) {
        Some(Projection::Joined)
            if held_in_local
                || observed.is_some_and(names_a_type)
                || !boolean_reads_as_builtin(source) =>
        {
            (OracleKind::SmokeOnly, OracleStrength::Smoke)
        }
        Some(Projection::Truthiness) => (OracleKind::SmokeOnly, OracleStrength::Smoke),
        Some(Projection::Relational) => (OracleKind::RelationalCheck, OracleStrength::Weak),
        Some(Projection::Preserve | Projection::Joined) | None => grade,
    }
}

/// Whether a cast or a type argument stands in `expr`. The rule that reads the
/// owner's calls out of the text cannot tell a type's name from a local.
fn names_a_type(expr: &Expression<'_>) -> bool {
    struct FindsType(bool);
    impl<'a> Visit<'a> for FindsType {
        fn visit_ts_type(&mut self, _: &TSType<'a>) {
            self.0 = true;
        }
    }
    let mut finds = FindsType(false);
    finds.visit_expression(expr);
    finds.0
}

/// Whether the file mentions `Boolean` only as `Boolean(..)` or
/// `.filter(Boolean)`. Any other mention may declare the name, and the readers
/// that withdraw a check passing on both versions then stop at the call.
fn boolean_reads_as_builtin(source: &str) -> bool {
    if !source.contains("Boolean") {
        return true;
    }
    let masked = ts_mask_literals_and_comments(source);
    let word = |c: char| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$');
    masked.match_indices("Boolean").all(|(at, name)| {
        let before = &masked[..at];
        let after = &masked[at + name.len()..];
        if before.ends_with(word) || after.starts_with(word) {
            return true;
        }
        let declares = ["function", "*"];
        let before = before.trim_end();
        let after = after.trim_start();
        (after.starts_with('(') && !declares.iter().any(|head| before.ends_with(head)))
            || (after.starts_with(')') && before.ends_with(".filter("))
    })
}

/// A top-level const in this very callback, before the assertion. The
/// assertion context clears the slice when descending into a nested scope.
fn initializer<'s, 'a>(
    expr: &'s Expression<'a>,
    statements: &'s [Statement<'a>],
) -> &'s Expression<'a> {
    let Expression::Identifier(id) = expr.get_inner_expression() else {
        return expr;
    };
    for stmt in statements {
        let Statement::VariableDeclaration(decl) = stmt else {
            continue;
        };
        if decl.span.end > id.span.start {
            break;
        }
        if decl.declare || decl.kind != VariableDeclarationKind::Const {
            continue;
        }
        for item in &decl.declarations {
            if let BindingPattern::BindingIdentifier(binding) = &item.id
                && binding.name == id.name
                && let Some(init) = &item.init
            {
                return init;
            }
        }
    }
    expr
}

/// A builtin predicate passed by name as an element callback.
fn is_truthiness_predicate(callback: &Expression<'_>) -> bool {
    if matches!(
        global_name(callback),
        Some("Boolean" | "isNaN" | "isFinite")
    ) {
        return true;
    }
    callback.as_member_expression().is_some_and(|member| {
        matches!(
            (global_name(member.object()), member.static_property_name()),
            (
                Some("Number"),
                Some("isInteger" | "isSafeInteger" | "isFinite" | "isNaN")
            ) | (Some("Array"), Some("isArray"))
        )
    })
}

fn single_element_array(argument: Option<&Argument<'_>>) -> bool {
    let Some(Expression::ArrayExpression(array)) = argument
        .and_then(Argument::as_expression)
        .map(Expression::get_inner_expression)
    else {
        return false;
    };
    matches!(array.elements.as_slice(), [element] if element.as_expression().is_some())
}

fn single_argument<'s, 'a>(call: &'s CallExpression<'a>) -> Option<&'s Expression<'a>> {
    let [arg] = call.arguments.as_slice() else {
        return None;
    };
    arg.as_expression().map(Expression::get_inner_expression)
}

fn promise_value<'s, 'a>(expr: &'s Expression<'a>) -> Option<&'s Expression<'a>> {
    let Expression::CallExpression(call) = expr.get_inner_expression() else {
        return None;
    };
    let member = call.callee.as_member_expression()?;
    if member.static_property_name()? == "resolve" && is_name(member.object(), "Promise") {
        return single_argument(call);
    }
    None
}

fn is_name(expr: &Expression<'_>, name: &str) -> bool {
    matches!(expr.get_inner_expression(), Expression::Identifier(id) if id.name == name)
}

/// Accept only a builtin name or an explicit global qualification.
/// The rule is syntactic, like the original Boolean and Number predicates.
fn global_name<'s>(expr: &'s Expression<'_>) -> Option<&'s str> {
    let expr = expr.get_inner_expression();
    if let Expression::Identifier(id) = expr {
        return Some(id.name.as_str());
    }
    let member = expr.as_member_expression()?;
    if is_name(member.object(), "window") || is_name(member.object(), "globalThis") {
        member.static_property_name()
    } else {
        None
    }
}

/// Do not infer booleans from arbitrary truthy expected arguments.
/// Each spelling below produces a boolean even under strict equality.
fn fixed_boolean(expr: &Expression<'_>) -> Option<bool> {
    let mut expr = expr.get_inner_expression();
    let mut invert = false;
    let mut coerced = false;
    loop {
        match expr {
            Expression::BooleanLiteral(b) => return Some(b.value ^ invert),
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
                invert = !invert;
                expr = u.argument.get_inner_expression();
            }
            Expression::CallExpression(call) if global_name(&call.callee) == Some("Boolean") => {
                expr = single_argument(call)?;
            }
            _ if coerced => return constant_condition_value(expr).map(|b| b ^ invert),
            _ => return None,
        }
        coerced = true;
    }
}

/// A Boolean wrapper around a comparison keeps what that comparison
/// says, so `!` turns the outcome the assertion requires around.
fn truthiness(operand: &Expression<'_>, mut want: bool, depth: u8) -> Projection {
    let mut operand = operand.get_inner_expression();
    loop {
        match operand {
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
                want = !want;
                operand = u.argument.get_inner_expression();
            }
            Expression::CallExpression(call) if global_name(&call.callee) == Some("Boolean") => {
                let Some(value) = call.arguments.first().and_then(Argument::as_expression) else {
                    return Projection::Truthiness;
                };
                operand = value.get_inner_expression();
            }
            _ => break,
        }
    }
    if matches!(operand, Expression::BinaryExpression(b) if b.operator.is_equality()) {
        // `!(get(x) !== 4)` against `false` still only rules 4 out.
        projection(operand, want, depth + 1).unwrap_or(Projection::Preserve)
    } else if matches!(operand, Expression::LogicalExpression(_))
        && every_clause_pins(operand, want, depth).is_some()
    {
        Projection::Joined
    } else {
        Projection::Truthiness
    }
}

/// Whether `clause` coming out as `want` fixes the result of every call it
/// compares: `get(1) === 2 && get(2) === 3` when true, `get(1) !== 2 ||
/// get(2) !== 3` when false. One clause that leaves its value open
/// (`get(1) > 0 && n === 2`) may be the only one that reads the owner, so
/// all of them must pin (#21991). All call one function, which is returned: a
/// clause about something else (`list.indexOf(2) === 1`) can be one that no
/// reader follows, and a blind check would then keep its credit.
fn every_clause_pins<'s>(clause: &'s Expression<'_>, want: bool, depth: u8) -> Option<Callee<'s>> {
    if depth >= 8 {
        return None;
    }
    match clause.get_inner_expression() {
        Expression::LogicalExpression(logical) => {
            // The result shows both operands only when neither can be skipped.
            if !matches!(
                (logical.operator, want),
                (LogicalOperator::And, true) | (LogicalOperator::Or, false)
            ) {
                return None;
            }
            let left = every_clause_pins(&logical.left, want, depth + 1)?;
            let right = every_clause_pins(&logical.right, want, depth + 1)?;
            (left == right).then_some(left)
        }
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
            every_clause_pins(&u.argument, !want, depth + 1)
        }
        Expression::BinaryExpression(binary) => {
            let equal = match binary.operator {
                BinaryOperator::StrictEquality => true,
                BinaryOperator::StrictInequality => false,
                // `get(1) == "2"` also holds for the number.
                _ => return None,
            };
            // Two results that agree (`get(1) === get(1)`), or a part of one
            // (`get(1).length === 2`), leave the value open.
            if equal != want {
                return None;
            }
            match (
                is_written_value(&binary.left),
                is_written_value(&binary.right),
            ) {
                (false, true) => plain_callee(&binary.left),
                (true, false) => plain_callee(&binary.right),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A function by name, or by receiver and method.
type Callee<'s> = (&'s str, Option<&'s str>);

struct FindsCall(bool);

impl<'a> Visit<'a> for FindsCall {
    fn visit_call_expression(&mut self, _: &CallExpression<'a>) {
        self.0 = true;
    }
}

/// `get(1)` or `api.get(1)`, not `get(1).trim()`, `String(n)` or
/// `parse(get(1))`: what a call makes of the result can hide its value.
fn plain_callee<'s>(expr: &'s Expression<'_>) -> Option<Callee<'s>> {
    let Expression::CallExpression(call) = expr.get_inner_expression() else {
        return None;
    };
    let callee = call.callee.get_inner_expression();
    let (root, method) = match callee {
        Expression::StaticMemberExpression(member) => (
            member.object.get_inner_expression(),
            Some(member.property.name.as_str()),
        ),
        _ => (callee, None),
    };
    let Expression::Identifier(name) = root else {
        return None;
    };
    let plain = !matches!(
        global_name(root),
        Some(
            "Boolean"
                | "String"
                | "Number"
                | "BigInt"
                | "Math"
                | "Object"
                | "Array"
                | "JSON"
                | "Reflect"
                | "parseInt"
                | "parseFloat"
                | "encodeURIComponent"
        )
    ) && !call.arguments.iter().any(|argument| {
        let mut finds = FindsCall(false);
        finds.visit_argument(argument);
        finds.0
    });
    plain.then_some((name.name.as_str(), method))
}

/// A number, a string or `null` written out.
fn is_written_value(expr: &Expression<'_>) -> bool {
    match expr.get_inner_expression() {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::TemplateLiteral(text) => text.expressions.is_empty(),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => matches!(
            u.argument.get_inner_expression(),
            Expression::NumericLiteral(_) | Expression::BigIntLiteral(_)
        ),
        _ => false,
    }
}

fn projection(expr: &Expression<'_>, want: bool, depth: u8) -> Option<Projection> {
    // Only inspect a bounded number of nested boolean wrappers.
    if depth >= 8 {
        return None;
    }
    match expr.get_inner_expression() {
        Expression::BinaryExpression(binary) => {
            let op = binary.operator;
            if op.is_compare() || op.is_relational() {
                return Some(Projection::Relational);
            }
            let unequal = matches!(
                op,
                BinaryOperator::Inequality | BinaryOperator::StrictInequality
            );
            if unequal || op == BinaryOperator::StrictEquality {
                for (side, other) in [(&binary.left, &binary.right), (&binary.right, &binary.left)]
                {
                    let Some(b) = fixed_boolean(other) else {
                        continue;
                    };
                    // An outer inequality can affirm an exact comparison:
                    // (get(x) === 2) !== false still pins 2.
                    let inner_want = if unequal { want != b } else { want == b };
                    if let Some(inner) = projection(side, inner_want, depth + 1) {
                        return Some(inner);
                    }
                }
            }
            // For a value of unknown type, success only excludes one value.
            // A failed exclusion can pin it, as in (get(x) !== 2) === false.
            if unequal && want {
                Some(Projection::Relational)
            } else {
                op.is_equality().then_some(Projection::Preserve)
            }
        }
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
            Some(truthiness(&u.argument, !want, depth))
        }
        Expression::LogicalExpression(logical) => {
            let identity = match logical.operator {
                LogicalOperator::And => true,
                LogicalOperator::Or => false,
                _ => return None,
            };
            if fixed_boolean(&logical.right) != Some(identity) {
                return None;
            }
            projection(&logical.left, want, depth + 1)
        }
        Expression::ConditionalExpression(cond) => {
            let consequent = fixed_boolean(&cond.consequent)?;
            (consequent != fixed_boolean(&cond.alternate)?)
                .then(|| truthiness(&cond.test, want == consequent, depth))
        }
        Expression::CallExpression(call) => predicate(call, want, depth),
        Expression::ChainExpression(chain) => match &chain.expression {
            ChainElement::CallExpression(call) => predicate(call, want, depth),
            _ => None,
        },
        _ => None,
    }
}

fn predicate(call: &CallExpression<'_>, want: bool, depth: u8) -> Option<Projection> {
    match global_name(&call.callee) {
        Some("Boolean") => {
            // Boolean reads only its first argument.
            let value = call.arguments.first()?.as_expression()?;
            return Some(truthiness(value, want, depth));
        }
        Some("isNaN" | "isFinite") => return Some(Projection::Truthiness),
        _ => {}
    }
    let member = call.callee.as_member_expression()?;
    let method = member.static_property_name()?;
    let object = member.object().get_inner_expression();
    match (global_name(object), method) {
        (Some("Number"), "isInteger" | "isSafeInteger" | "isFinite" | "isNaN")
        | (Some("Array"), "isArray")
        | (Some("Object"), "hasOwn") => return Some(Projection::Truthiness),
        _ => {}
    }
    match (object, method) {
        (Expression::CallExpression(string), "startsWith" | "includes")
            if global_name(&string.callee) == Some("String") =>
        {
            Some(Projection::Truthiness)
        }
        (Expression::RegExpLiteral(regex), "test") => {
            if super::error_payload_guard::plain_anchored_regex_text(regex.raw?.as_str()).is_none()
            {
                Some(Projection::Truthiness)
            } else if want {
                Some(Projection::Preserve)
            } else {
                // A miss rules out one string.
                Some(Projection::Relational)
            }
        }
        (Expression::NewExpression(set), "has") if global_name(&set.callee) == Some("Set") => {
            // Only a hit in a set of one value pins that value: any hit
            // among several, and any miss, leaves it open.
            Some(if want && single_element_array(set.arguments.first()) {
                Projection::Preserve
            } else {
                Projection::Relational
            })
        }
        (Expression::ArrayExpression(array), "some" | "every") => {
            // `[get(x), 2].some(..)` can hold through the other element.
            if method == "some" && want && array.elements.len() > 1 {
                return Some(Projection::Relational);
            }
            if let Some(Expression::ArrowFunctionExpression(callback)) = single_argument(call)
                && callback.expression
                && !callback.r#async
                && let [Statement::ExpressionStatement(stmt)] = callback.body.statements.as_slice()
                && let Some(kind) = projection(&stmt.expression, want, depth + 1)
            {
                // Like a local that holds the join, a callback is not looked
                // into by the readers that withdraw blind checks.
                return Some(match kind {
                    Projection::Joined => Projection::Truthiness,
                    other => other,
                });
            }
            // `.some(Boolean)` and its like project each element.
            if let Some(name) = single_argument(call)
                && is_truthiness_predicate(name)
            {
                return Some(Projection::Truthiness);
            }
            Some(Projection::Preserve)
        }
        _ => None,
    }
}
