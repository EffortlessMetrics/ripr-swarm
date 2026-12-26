//! #21011: the replaced line gave the owner's result as one constant, and
//! every related test pins exactly that constant.
//!
//! `assert_eq!(total(&[]), 0)` passes on `out` and passes on the `0` that
//! `out` replaced, because the old owner answered `0` wherever it reached that
//! line. The owner's other lines are the same on both sides, so a pinned call
//! that leaves before the line cannot tell the versions apart either.

use super::super::owner_value_sink::{macro_arguments, parse_expression};
use super::super::unary_tail::SoleReplacedLine;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::TestFact as TestSummary;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, WalkEvent, ast, ast::HasArgList};

/// A value a constant tail and a test's expectation can both spell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Constant {
    Integer(i128),
    Bool(bool),
    Text(String),
    EmptyList,
    None,
    Wrapped(&'static str, Box<Constant>),
}

/// The constant the old owner returned from the replaced line: the whole line
/// is the body's tail expression or one `return` statement.
pub(super) fn removed_constant(line: &SoleReplacedLine) -> Option<Constant> {
    let old = line.old.trim();
    // Cheap refusal before the parse: a constant spells no binding.
    if old.is_empty() || old.len() > 80 {
        return None;
    }
    // A constant that replaces a constant is either the same value, which
    // needs no test, or one that every test reaching the line notices.
    if spells_a_constant(&line.current) {
        return None;
    }
    let parse = parse_clean_source_file(&line.baseline)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    // The new line can change what the caller holds, which a test can see
    // while the returned value stays the same.
    if function
        .param_list()
        .is_some_and(|parameters| parameters.syntax().text().to_string().contains("&mut"))
    {
        return None;
    }
    let returned_type = function.ret_type()?.ty()?.syntax().text().to_string();
    let body = function.body()?;
    let on_the_line = |node: &ra_ap_syntax::SyntaxNode| {
        let start = usize::from(node.text_range().start());
        line.baseline
            .get(..start)
            .is_some_and(|before| before.matches('\n').count() == line.offset)
    };
    let tail = body
        .tail_expr()
        .filter(|tail| on_the_line(tail.syntax()) && tail.syntax().text() == old);
    let returned = || {
        body.syntax()
            .descendants()
            .filter_map(ast::ReturnExpr::cast)
            .find(|exit| {
                on_the_line(exit.syntax())
                    && old.strip_suffix(';').unwrap_or(old).trim_end() == exit.syntax().text()
                    && exit
                        .syntax()
                        .ancestors()
                        .skip(1)
                        .take_while(|node| node != body.syntax())
                        .all(|node| {
                            !ast::ClosureExpr::can_cast(node.kind())
                                && !ast::Fn::can_cast(node.kind())
                                && !ast::BlockExpr::cast(node)
                                    .is_some_and(|block| block.modifier().is_some())
                        })
            })?
            .expr()
    };
    constant(&tail.or_else(returned)?, &returned_type)
}

/// Whether `line` returns an expression that reads no name: a literal, literal
/// arithmetic, a `concat!`, or another constant [`constant`] reads.
fn spells_a_constant(line: &str) -> bool {
    let Some(expression) = parse_expression(line.trim().trim_end_matches(';').trim_end()) else {
        return false;
    };
    let value = match expression {
        ast::Expr::ReturnExpr(exit) => exit.expr(),
        value => Some(value),
    };
    value.is_some_and(|value| {
        constant(&value, "").is_some()
            || value
                .syntax()
                .descendants()
                .filter_map(ast::Expr::cast)
                .all(|part| match part {
                    ast::Expr::Literal(_)
                    | ast::Expr::BinExpr(_)
                    | ast::Expr::PrefixExpr(_)
                    | ast::Expr::ParenExpr(_)
                    | ast::Expr::CastExpr(_) => true,
                    ast::Expr::MacroExpr(call) => call
                        .macro_call()
                        .and_then(|call| call.path())
                        .is_some_and(|path| path.syntax().text() == "concat"),
                    _ => false,
                })
    })
}

/// An example pin when each use of `owner` in `tests` is an assertion that
/// its result is `expected`. `None` when some use is anything else, so a
/// result bound first or an expected value read from a table keeps its
/// present reading. So does a test that asserts something else or calls
/// anything else, since either can notice what the pins do not.
pub(super) fn every_use_pins(
    owner: &str,
    expected: &Constant,
    tests: &[&TestSummary],
    owner_has_other_callers: bool,
) -> Option<String> {
    let mut example = None;
    for test in tests {
        let uses = word_count(&mask_comments_and_strings(&test.body), owner)
            .saturating_sub(usize::from(test.name == owner));
        if uses == 0 {
            // It may run the owner through another function.
            if owner_has_other_callers {
                return None;
            }
            continue;
        }
        if test.attrs.iter().any(|attr| attr.contains("should_panic")) {
            return None;
        }
        let pins: Vec<_> = test
            .assertions
            .iter()
            .filter(|assertion| pins(&assertion.text, owner, expected))
            .collect();
        if pins.len() != uses
            || !runs_only_pins(&test.body, owner, expected, owner_has_other_callers)
        {
            return None;
        }
        example = example.or_else(|| pins.first().map(|pin| pin.text.trim().to_string()));
    }
    example
}

/// Whether `body`, a whole test function, asserts nothing but pins of `owner`
/// and calls nothing else that could run it: only constructors and plain
/// conversions may stand beside the pins. Where another function calls the
/// owner, a constructor or a conversion may be that function, so only calls
/// that run no workspace code may.
fn runs_only_pins(
    body: &str,
    owner: &str,
    expected: &Constant,
    owner_has_other_callers: bool,
) -> bool {
    let Some(parse) = parse_clean_source_file(body) else {
        return false;
    };
    let mut walk = parse.tree().syntax().preorder();
    while let Some(event) = walk.next() {
        let WalkEvent::Enter(node) = event else {
            continue;
        };
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            let text = node.text().to_string();
            let list = call
                .path()
                .is_some_and(|path| path.syntax().text() == "vec")
                && !text.contains('(');
            if !list
                && (!pins(&text, owner, expected)
                    || owner_has_other_callers && !arguments_run_only_owner(&call, owner))
            {
                return false;
            }
            walk.skip_subtree();
        } else if let Some(call) = ast::CallExpr::cast(node.clone()) {
            let named = call.expr().map(|callee| callee.syntax().text().to_string());
            let constructs = named.as_deref().is_some_and(|callee| {
                let name = callee.rsplit("::").next().unwrap_or(callee);
                name.starts_with(char::is_uppercase)
                    || callee != name && matches!(name, "new" | "default" | "from")
            });
            if !constructs || owner_has_other_callers && !runs_no_workspace_call(&call) {
                return false;
            }
        } else if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            let converts = call.name_ref().is_some_and(|name| {
                matches!(
                    name.text(),
                    "to_string" | "to_owned" | "to_vec" | "into" | "iter" | "into_iter"
                )
            });
            if !converts || owner_has_other_callers && !converts_a_literal(&call) {
                return false;
            }
        }
    }
    true
}

/// Whether the pin `call` runs, beside `owner`, only calls that cannot run
/// `owner` in turn.
fn arguments_run_only_owner(call: &ast::MacroCall, owner: &str) -> bool {
    let Some(arguments) = macro_arguments(call) else {
        return false;
    };
    arguments.iter().all(|argument| {
        parse_expression(argument).is_some_and(|argument| {
            argument
                .syntax()
                .descendants()
                .filter_map(ast::Expr::cast)
                .all(|part| match &part {
                    ast::Expr::CallExpr(call) => {
                        calls(&part, owner) || runs_no_workspace_call(call)
                    }
                    // `.unwrap()`, `.is_empty()` and the like on the result.
                    ast::Expr::MethodCallExpr(call) => {
                        calls(&part, owner)
                            || call.receiver().is_some_and(|result| calls(&result, owner))
                            || converts_a_literal(call)
                    }
                    ast::Expr::MacroExpr(_) => {
                        let text = part.syntax().text().to_string();
                        text.starts_with("vec!") && !text.contains('(')
                    }
                    _ => true,
                })
        })
    })
}

/// Whether `call` builds a tuple struct or a variant, or is a standard
/// constructor that takes no value of a workspace type.
fn runs_no_workspace_call(call: &ast::CallExpr) -> bool {
    let Some(callee) = call.expr().map(|callee| callee.syntax().text().to_string()) else {
        return false;
    };
    let mut arguments = call.arg_list().into_iter().flat_map(|list| list.args());
    match callee.as_str() {
        "String::from" => matches!(arguments.next(), Some(ast::Expr::Literal(_))),
        "String::new" | "Vec::new" => true,
        _ => {
            callee.starts_with("Vec::<") && callee.ends_with(">::new")
                || callee
                    .rsplit("::")
                    .next()
                    .is_some_and(|name| name.starts_with(char::is_uppercase))
        }
    }
}

/// Whether `call` is `to_string` or `to_owned` on a literal. `into` may run a
/// `From` of the workspace.
fn converts_a_literal(call: &ast::MethodCallExpr) -> bool {
    matches!(call.receiver(), Some(ast::Expr::Literal(_)))
        && call
            .name_ref()
            .is_some_and(|name| matches!(name.text(), "to_string" | "to_owned"))
}

fn word_count(code: &str, word: &str) -> usize {
    code.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|part| *part == word)
        .count()
}

/// Whether `assertion` holds exactly when a call of `owner` gives `expected`.
fn pins(assertion: &str, owner: &str, expected: &Constant) -> bool {
    let Some(call) = macro_call(assertion) else {
        return false;
    };
    let Some(arguments) = macro_arguments(&call) else {
        return false;
    };
    let name = call.path().map(|path| path.syntax().text().to_string());
    match (name.as_deref(), arguments.as_slice()) {
        (Some("assert_eq"), [left, right, ..]) => {
            [(left, right), (right, left)]
                .into_iter()
                .any(|(actual, wanted)| {
                    parse_expression(actual)
                        .and_then(|actual| seen_through(&actual, owner, expected))
                        .is_some_and(|seen| {
                            parse_expression(wanted)
                                // The expectation has the constant's type, so a bare
                                // `Default::default()` is not read here.
                                .and_then(|wanted| constant(&wanted, ""))
                                .is_some_and(|wanted| wanted == *seen)
                        })
                })
        }
        (Some("assert"), [condition, ..]) => match parse_expression(condition) {
            Some(ast::Expr::PrefixExpr(negated)) => {
                *expected == Constant::Bool(false)
                    && negated.op_kind() == Some(ast::UnaryOp::Not)
                    && negated.expr().is_some_and(|inner| calls(&inner, owner))
            }
            Some(condition) if calls(&condition, owner) => *expected == Constant::Bool(true),
            Some(ast::Expr::MethodCallExpr(check)) => {
                let holds = match check
                    .name_ref()
                    .map(|name| name.text().to_string())
                    .as_deref()
                {
                    Some("is_empty") => {
                        matches!(expected, Constant::EmptyList)
                            || *expected == Constant::Text(String::new())
                    }
                    Some("is_none") => *expected == Constant::None,
                    _ => false,
                };
                holds && check.receiver().is_some_and(|result| calls(&result, owner))
            }
            _ => false,
        },
        _ => false,
    }
}

/// What `actual` gives where a call of `owner` gives `expected`: the constant
/// itself for the bare call, and the value inside its `Ok` or `Some` for
/// `.unwrap()` and `.expect(<literal>)` on the call.
fn seen_through<'a>(
    actual: &ast::Expr,
    owner: &str,
    expected: &'a Constant,
) -> Option<&'a Constant> {
    if calls(actual, owner) {
        return Some(expected);
    }
    let ast::Expr::MethodCallExpr(opened) = actual else {
        return None;
    };
    let name = opened.name_ref()?;
    let mut arguments = opened.arg_list()?.args();
    let opens = matches!(
        (name.text(), arguments.next(), arguments.next()),
        ("unwrap", None, None) | ("expect", Some(ast::Expr::Literal(_)), None)
    );
    match expected {
        Constant::Wrapped("Ok" | "Some", inner) if opens && calls(&opened.receiver()?, owner) => {
            Some(inner)
        }
        _ => None,
    }
}

fn calls(expression: &ast::Expr, owner: &str) -> bool {
    match expression {
        ast::Expr::CallExpr(call) => matches!(call.expr(), Some(ast::Expr::PathExpr(callee))
            if callee
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| name.text() == owner)),
        ast::Expr::MethodCallExpr(call) => call.name_ref().is_some_and(|name| name.text() == owner),
        _ => false,
    }
}

fn macro_call(text: &str) -> Option<ast::MacroCall> {
    match parse_expression(text.trim().trim_end_matches(';'))? {
        ast::Expr::MacroExpr(call) => call.macro_call(),
        _ => None,
    }
}

/// The constant `expression` spells, where a `Default::default()` takes the
/// default of `returned_type`.
fn constant(expression: &ast::Expr, returned_type: &str) -> Option<Constant> {
    match expression {
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::IntNumber(number) => i128::try_from(number.value().ok()?)
                .ok()
                .map(Constant::Integer),
            ast::LiteralKind::Bool(value) => Some(Constant::Bool(value)),
            ast::LiteralKind::String(text) => Some(Constant::Text(text.value().ok()?.into_owned())),
            _ => None,
        },
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => {
            match constant(&prefix.expr()?, "")? {
                Constant::Integer(value) => value.checked_neg().map(Constant::Integer),
                _ => None,
            }
        }
        ast::Expr::ParenExpr(inner) => constant(&inner.expr()?, returned_type),
        ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => {
            constant(&inner.expr()?, returned_type)
        }
        ast::Expr::ArrayExpr(array) => array
            .exprs()
            .next()
            .is_none()
            .then_some(Constant::EmptyList),
        ast::Expr::MacroExpr(call) => {
            let call = call.macro_call()?;
            (call.path()?.syntax().text() == "vec"
                && macro_arguments(&call).is_some_and(|arguments| arguments.is_empty()))
            .then_some(Constant::EmptyList)
        }
        ast::Expr::PathExpr(path) => (path.syntax().text() == "None").then_some(Constant::None),
        ast::Expr::MethodCallExpr(call) => {
            let plain = call.arg_list()?.args().next().is_none()
                && matches!(call.name_ref()?.text(), "to_string" | "to_owned" | "into");
            match call.receiver()? {
                text @ ast::Expr::Literal(_) if plain => match constant(&text, "")? {
                    text @ Constant::Text(_) => Some(text),
                    _ => None,
                },
                _ => None,
            }
        }
        ast::Expr::CallExpr(call) => {
            let callee = call.expr()?.syntax().text().to_string();
            let mut arguments = call.arg_list()?.args();
            match (callee.as_str(), arguments.next(), arguments.next()) {
                ("String::new" | "String::default", None, None) => {
                    Some(Constant::Text(String::new()))
                }
                ("String::from", Some(text @ ast::Expr::Literal(_)), None) => {
                    match constant(&text, "")? {
                        text @ Constant::Text(_) => Some(text),
                        _ => None,
                    }
                }
                ("Default::default", None, None) => default_of(returned_type),
                ("Some", Some(inner), None) => wrapped("Some", &inner),
                ("Ok", Some(inner), None) => wrapped("Ok", &inner),
                ("Err", Some(inner), None) => wrapped("Err", &inner),
                (path, None, None) => {
                    let element = path.strip_prefix("Vec")?;
                    let element = element
                        .strip_suffix("::new")
                        .or_else(|| element.strip_suffix("::default"))?;
                    (element.is_empty() || element.starts_with("::<") && element.ends_with('>'))
                        .then_some(Constant::EmptyList)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn wrapped(variant: &'static str, inner: &ast::Expr) -> Option<Constant> {
    Some(Constant::Wrapped(variant, Box::new(constant(inner, "")?)))
}

fn default_of(returned_type: &str) -> Option<Constant> {
    match returned_type {
        "bool" => Some(Constant::Bool(false)),
        "String" | "&str" | "&'static str" => Some(Constant::Text(String::new())),
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64" | "i128"
        | "isize" => Some(Constant::Integer(0)),
        generic if generic.starts_with("Vec<") => Some(Constant::EmptyList),
        generic if generic.starts_with("Option<") => Some(Constant::None),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
