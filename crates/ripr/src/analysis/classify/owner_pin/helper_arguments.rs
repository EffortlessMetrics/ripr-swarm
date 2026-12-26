//! RIPR-SPEC-0197 "Check-helper argument pins": a test-local check helper
//! whose assertion compares two of its own parameters reads, at the test's
//! eager call of it, as comparing the two arguments that call passes. No
//! general value flow: an argument is read as written, or through one
//! once-used `let` in the test's own block.

use super::{
    HelperLoan, RustIndex, TestSummary, bound_owner_initializer, is_plain_identifier,
    wrapper_may_be_rebound,
};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasName},
};

/// The parameter types a helper may compare with the standard `==`: the
/// primitive scalars and `String`, each of which compares by value and takes
/// no coercion at the call. `&str` is left out: a `&W` whose `Deref` targets
/// `str` coerces into it and compares only that view.
const BY_VALUE_TYPES: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32",
    "u64", "u128", "usize", "String",
];

/// The test-scope texts the helper's `compared` parameters stand for at the
/// `skip`th of the test's eager calls of it whose readable arguments `pins`
/// accepts (an unrelated earlier call such as `check(0, 0)` does not hide a
/// later one, and the caller moves past a call a later gate refuses), or `None` when the helper does not compare two distinct
/// plain parameters of one by-value type, or no call qualifies. Boolean
/// literals stay literals; another plain identifier is read through its one
/// `let` ([`bound_owner_initializer`]): bound once, immutable, in the test's
/// own block, and used only by this call.
pub(super) fn substituted_operands(
    test: &TestSummary,
    loan: &HelperLoan,
    compared: [&str; 2],
    owner: &str,
    index: &RustIndex,
    pins: impl Fn(&[String; 2]) -> bool,
    skip: usize,
) -> Option<[String; 2]> {
    let position = |name: &str| {
        loan.parameters
            .iter()
            .position(|param| param == name.trim())
    };
    let (left, right) = (position(compared[0])?, position(compared[1])?);
    if left == right {
        return None;
    }
    let types = parameter_types(&loan.helper, &loan.name)?;
    let (Some(left_type), Some(right_type)) = (types.get(left), types.get(right)) else {
        return None;
    };
    if !compares_by_value(left_type, right_type, index) {
        return None;
    }
    loan.call_lines
        .iter()
        .filter_map(|line| {
            let text = test.body.lines().nth(line.checked_sub(test.start_line)?)?;
            let arguments = call_arguments(text, &loan.name)?;
            if arguments.len() != loan.parameters.len() {
                return None;
            }
            let read = |at: usize| -> Option<String> {
                let argument = arguments.get(at)?.trim();
                if matches!(argument, "true" | "false") {
                    Some(argument.to_string())
                } else if is_plain_identifier(argument) {
                    bound_owner_initializer(test, argument, owner, *line)
                        .map(|init| init.trim().to_string())
                } else {
                    Some(argument.to_string())
                }
            };
            let pair = [read(left)?, read(right)?];
            pins(&pair).then_some(pair)
        })
        .nth(skip)
}

/// Whether `==` between parameters of these declared types compares their
/// values: `impl PartialEq<B> for A` may make `a == b` ignore its operands
/// when the two types differ, or when either is a workspace type.
fn compares_by_value(left_type: &str, right_type: &str, index: &RustIndex) -> bool {
    left_type == right_type
        && BY_VALUE_TYPES.contains(&left_type)
        && !wrapper_may_be_rebound(left_type, index)
}

/// The declared type text of each of `name`'s parameters, in order.
fn parameter_types(helper: &str, name: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(helper)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|function| function.name().is_some_and(|found| found.text() == name))?;
    function
        .param_list()?
        .params()
        .map(|param| {
            let ty = param.ty()?.syntax().text().to_string();
            Some(ty.split_whitespace().collect::<String>())
        })
        .collect()
}

/// The argument texts of the one call statement `text` holds when that
/// statement is exactly `name(..);` or the propagated form `name(..)?;`.
fn call_arguments(text: &str, name: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(&format!("fn ripr_call() {{ {} }}", text.trim()))?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let statements = function.body()?.stmt_list()?;
    let mut statements = statements.statements();
    let (Some(ast::Stmt::ExprStmt(statement)), None) = (statements.next(), statements.next())
    else {
        return None;
    };
    let call = match statement.expr()? {
        ast::Expr::CallExpr(call) => call,
        ast::Expr::TryExpr(try_expr) => match try_expr.expr()? {
            ast::Expr::CallExpr(call) => call,
            _ => return None,
        },
        _ => return None,
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.path()?;
    if path.qualifier().is_some() || path.syntax().text() != name {
        return None;
    }
    Some(
        call.arg_list()?
            .args()
            .map(|argument| argument.syntax().text().to_string())
            .collect(),
    )
}

/// The literal text `operand` stands for as an expected value: a literal
/// (`4`, `-1.5`, `'x'`, `true`, `"text"`), or `String::from("text")` read as
/// `"text"` while no workspace item may rebind `String` or `From`. A local
/// `trait From` is refused as a precaution: under the ordinary prelude it
/// makes `String::from(..)` ambiguous (E0034), but a scope without the
/// implicit prelude could bind it to a conversion that calls the owner.
pub(super) fn expected_literal(operand: &str, index: &RustIndex) -> Option<String> {
    let parse = parse_clean_source_file(&format!("const RIPR: () = {};", operand.trim()))?;
    let expression = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Const::cast)?
        .body()?;
    let literal = |expression: &ast::Expr| match expression {
        ast::Expr::Literal(_) => Some(expression.syntax().text().to_string()),
        _ => None,
    };
    match &expression {
        ast::Expr::Literal(_) => literal(&expression),
        ast::Expr::PrefixExpr(negated)
            if negated.op_kind() == Some(ast::UnaryOp::Neg)
                && negated.expr().is_some_and(|inner| {
                    matches!(&inner, ast::Expr::Literal(found)
                        if matches!(found.kind(), ast::LiteralKind::IntNumber(_) | ast::LiteralKind::FloatNumber(_)))
                }) =>
        {
            Some(expression.syntax().text().to_string())
        }
        ast::Expr::CallExpr(call) => {
            let ast::Expr::PathExpr(callee) = call.expr()? else {
                return None;
            };
            if callee.path()?.syntax().text() != "String::from"
                || wrapper_may_be_rebound("String", index)
                || wrapper_may_be_rebound("From", index)
            {
                return None;
            }
            let mut arguments = call.arg_list()?.args();
            let (Some(ast::Expr::Literal(found)), None) = (arguments.next(), arguments.next())
            else {
                return None;
            };
            matches!(found.kind(), ast::LiteralKind::String(_))
                .then(|| found.syntax().text().to_string())
        }
        _ => None,
    }
}

/// trap-shine-debug-exact-control, generalized: the call `operand` renders
/// when it is `format!(template, call)` with one `{}` or `{:?}` placeholder
/// and literal text around it, and the string literal `expected` holds that
/// same text around a non-empty middle. A primitive scalar's std `Display`
/// and `Debug` text differs for every value but NaN, and the fixed text
/// around it fixes where the middle starts and ends, so the comparison pins
/// the value; a middle of `NaN` is refused (#7905). Templates and expected
/// literals with escapes other than `\"` and `\\`, raw strings, width,
/// precision, alternate and hex flags, positional or named arguments and
/// extra arguments are refused.
pub(super) fn rendered_template_call<'a>(operand: &'a str, expected: &str) -> Option<&'a str> {
    let inner = operand
        .trim()
        .strip_prefix("format!")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let (template, call) = template_and_call(inner)?;
    let (prefix, suffix) = template_parts(&string_contents(template)?)?;
    let expected = string_contents(expected)?;
    let middle = expected
        .strip_prefix(prefix.as_str())?
        .strip_suffix(suffix.as_str())?;
    (!middle.is_empty() && middle != "NaN").then_some(call)
}

/// #18826: the call inside `operand` when it renders the call's value through
/// `Display` as `format!("{}", <call>)` with exactly that template, and
/// `expected` is a plain string literal. Which `Display` impl the call's type
/// has is the caller's question; this reads only the spelling. `{:?}` and
/// every other template or flag refuse. `<call>.to_string()` is not read:
/// method resolution may pick a `to_string` other than `ToString`'s (a
/// blanket-implemented trait with a by-value `to_string(self)`, an inherent
/// method a macro writes), which nothing short of resolving the call rules
/// out, while `format!("{}", ..)` names `Display` itself.
pub(super) fn display_rendered_call<'a>(operand: &'a str, expected: &str) -> Option<&'a str> {
    string_contents(expected)?;
    let inner = operand
        .trim()
        .strip_prefix("format!")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let (template, call) = template_and_call(inner)?;
    (string_contents(template)? == "{}").then_some(call)
}

/// The template and the one argument of a `format!` argument list. The
/// wrapped call must be the whole statement: text chained after the
/// closing parenthesis (`format!(..).len().to_string()`) leaves `inner`
/// unbalanced, and the wrapper then parses as a method call on it.
fn template_and_call(inner: &str) -> Option<(&str, &str)> {
    let parse = parse_clean_source_file(&format!("fn ripr_args() {{ ripr({inner}); }}"))?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let mut statements = function.body()?.stmt_list()?.statements();
    let (Some(ast::Stmt::ExprStmt(statement)), None) = (statements.next(), statements.next())
    else {
        return None;
    };
    let ast::Expr::CallExpr(call) = statement.expr()? else {
        return None;
    };
    if !matches!(call.expr()?, ast::Expr::PathExpr(callee) if callee.syntax().text() == "ripr") {
        return None;
    }
    let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
    let [template, argument] = arguments.as_slice() else {
        return None;
    };
    // Offsets into `inner`: the wrapper text before it is fixed.
    let base = "fn ripr_args() { ripr(".len();
    let span = |expression: &ast::Expr| {
        let range = expression.syntax().text_range();
        let start = usize::from(range.start()).checked_sub(base)?;
        let end = usize::from(range.end()).checked_sub(base)?;
        inner.get(start..end)
    };
    Some((span(template)?, span(argument)?))
}

/// The decoded text of a plain `"..."` literal whose only escapes are `\"`
/// and `\\`.
pub(super) fn string_contents(text: &str) -> Option<String> {
    let inner = text.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut decoded = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next()? {
                escaped @ ('"' | '\\') => decoded.push(escaped),
                _ => return None,
            },
            '"' => return None,
            ch => decoded.push(ch),
        }
    }
    Some(decoded)
}

/// The literal text before and after the one `{}` or `{:?}` placeholder of
/// a decoded format template, with `{{` and `}}` read as braces.
fn template_parts(template: &str) -> Option<(String, String)> {
    let (mut before, mut after) = (String::new(), String::new());
    let mut placeholders = 0usize;
    let mut rest = template;
    while let Some(ch) = rest.chars().next() {
        let out = if placeholders == 0 {
            &mut before
        } else {
            &mut after
        };
        if let Some(tail) = rest.strip_prefix("{{") {
            out.push('{');
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("}}") {
            out.push('}');
            rest = tail;
        } else if let Some(tail) = rest
            .strip_prefix("{}")
            .or_else(|| rest.strip_prefix("{:?}"))
        {
            placeholders += 1;
            rest = tail;
        } else if matches!(ch, '{' | '}') {
            return None;
        } else {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    (placeholders == 1).then_some((before, after))
}

#[cfg(test)]
mod tests;
