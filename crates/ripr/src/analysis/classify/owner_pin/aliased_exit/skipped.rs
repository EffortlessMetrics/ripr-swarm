//! Whether a test's own input keeps the owner away from the exits that may
//! return the added guard's error, so the assertion still notices the guard.

mod compared;

use std::collections::BTreeMap;

use ra_ap_syntax::ast::{self, HasArgList, HasName};
use ra_ap_syntax::{AstNode, Direction, SyntaxNode};

use super::{mentions, parse_clean_source_file};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::domain::OracleStrength;

use super::super::whole_word_offsets;

/// An input a condition reads.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Input {
    Text(String),
    Char(char),
    Int(i128),
    Bool(bool),
}

/// Whether an assertion of `test` compares a call of `owner` with the error
/// `qualifier::variant` and passes literals that keep the owner away from every
/// exit naming one of `shared`. `false` whenever a guard, a parameter or an
/// argument is not read.
pub(super) fn input_skips_every_exit(
    owner: &FunctionSummary,
    qualifier: &str,
    variant: &str,
    shared: &[&str],
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    let mut strong = test
        .assertions
        .iter()
        .filter(|assertion| assertion.strength == OracleStrength::Strong)
        .peekable();
    if strong.peek().is_none() {
        return false;
    }
    let Some(reader) = compared::TestReader::read(test, index) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&owner.body) else {
        return false;
    };
    let tree = parse.tree();
    let Some(function) = tree.syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(body) = function.body() else {
        return false;
    };
    let exits: Vec<SyntaxNode> = mentions(body.syntax(), qualifier)
        .filter(|(_, name)| shared.contains(&name.as_str()))
        .map(|(path, _)| path)
        .collect();
    !exits.is_empty()
        && strong
            .flat_map(|assertion| {
                reader.argument_values(&owner.name, qualifier, variant, &assertion.text)
            })
            .filter_map(|arguments| owner_values(&function, arguments))
            .any(|inputs| {
                exits
                    .iter()
                    .all(|exit| is_skipped(exit, &inputs) || returns_before(exit, variant, &inputs))
            })
}

/// Whether some `if` before `exit` returns for these inputs. One that names the
/// added error does not count: it is the added guard, or may be.
fn returns_before(exit: &SyntaxNode, variant: &str, inputs: &BTreeMap<String, Input>) -> bool {
    exit.ancestors()
        .take_while(|node| {
            !ast::Fn::can_cast(node.kind()) && !ast::ClosureExpr::can_cast(node.kind())
        })
        .filter(|node| {
            node.parent()
                .is_some_and(|parent| ast::StmtList::can_cast(parent.kind()))
        })
        .flat_map(|statement| {
            statement
                .siblings(Direction::Prev)
                .skip(1)
                .collect::<Vec<_>>()
        })
        .filter_map(|statement| {
            ast::IfExpr::cast(statement.clone())
                .or_else(|| statement.children().find_map(ast::IfExpr::cast))
                .filter(|_| !ast::LetStmt::can_cast(statement.kind()))
        })
        .any(|branch| {
            let Some(then) = branch.then_branch() else {
                return false;
            };
            let text = mask_comments_and_strings(&then.syntax().text().to_string());
            then.statements()
                .last()
                .map(|last| last.syntax().clone())
                .into_iter()
                .chain(then.tail_expr().map(|tail| tail.syntax().clone()))
                .last()
                .is_some_and(|last| {
                    ast::ReturnExpr::can_cast(last.kind())
                        || last
                            .first_child()
                            .is_some_and(|inner| ast::ReturnExpr::can_cast(inner.kind()))
                            && ast::ExprStmt::can_cast(last.kind())
                })
                && whole_word_offsets(&text, variant).is_empty()
                && branch
                    .condition()
                    .and_then(|condition| evaluate(&condition, inputs))
                    == Some(Input::Bool(true))
        })
}

/// Whether some `if` around `exit` takes its other branch.
fn is_skipped(exit: &SyntaxNode, inputs: &BTreeMap<String, Input>) -> bool {
    exit.ancestors()
        .filter_map(ast::IfExpr::cast)
        .any(|branch| {
            let holds = |block: Option<SyntaxNode>| {
                block.is_some_and(|block| block.text_range().contains_range(exit.text_range()))
            };
            let taken = branch
                .condition()
                .and_then(|condition| evaluate(&condition, inputs));
            let in_then = holds(branch.then_branch().map(|block| block.syntax().clone()));
            let in_else = holds(branch.else_branch().map(|other| match other {
                ast::ElseBranch::Block(block) => block.syntax().clone(),
                ast::ElseBranch::IfExpr(other) => other.syntax().clone(),
            }));
            match taken {
                Some(Input::Bool(false)) => in_then,
                Some(Input::Bool(true)) => in_else,
                _ => false,
            }
        })
}

/// The value of each parameter for one list of arguments, and of each local
/// that a plain `let` computes from them. A parameter that is no plain
/// immutable name, or that a local shadows, has none. `None` when the
/// arguments are not one for each parameter.
fn owner_values(
    function: &ast::Fn,
    arguments: Vec<Option<Input>>,
) -> Option<BTreeMap<String, Input>> {
    let list = function.param_list()?;
    let parameters: Vec<ast::Param> = list.params().collect();
    if list.self_param().is_some() || parameters.len() != arguments.len() {
        return None;
    }
    // The name a pattern binds, when nothing else in the function binds it.
    let sole_name = |pattern: Option<ast::Pat>| {
        let Some(ast::Pat::IdentPat(pattern)) = pattern else {
            return None;
        };
        let name = pattern.name()?.text().to_string();
        let bound = function
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|other| other.name().is_some_and(|other| other.text() == name))
            .count();
        (pattern.mut_token().is_none() && bound == 1).then_some(name)
    };
    let mut values = BTreeMap::new();
    for (parameter, value) in parameters.iter().zip(arguments) {
        let exclusive = parameter
            .ty()
            .is_some_and(|ty| ty.syntax().text().to_string().contains("mut "));
        if !exclusive
            && let Some(value) = value
            && let Some(name) = sole_name(parameter.pat())
        {
            values.insert(name, value);
        }
    }
    for local in function
        .body()?
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
    {
        if let Some(name) = sole_name(local.pat())
            && let Some(value) = local
                .initializer()
                .and_then(|value| evaluate(&value, &values))
        {
            values.insert(name, value);
        }
    }
    Some(values)
}

/// The value of a condition over literals and the read parameters.
fn evaluate(expression: &ast::Expr, inputs: &BTreeMap<String, Input>) -> Option<Input> {
    match expression {
        ast::Expr::ParenExpr(inner) => evaluate(&inner.expr()?, inputs),
        ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => {
            evaluate(&inner.expr()?, inputs)
        }
        ast::Expr::PathExpr(path) => inputs.get(&path.syntax().text().to_string()).cloned(),
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::String(text) => Some(Input::Text(text.value().ok()?.into_owned())),
            ast::LiteralKind::Char(text) => Some(Input::Char(text.value().ok()?)),
            ast::LiteralKind::IntNumber(number) => {
                Some(Input::Int(i128::try_from(number.value().ok()?).ok()?))
            }
            ast::LiteralKind::Bool(value) => Some(Input::Bool(value)),
            _ => None,
        },
        ast::Expr::PrefixExpr(prefix) => {
            match (prefix.op_kind()?, evaluate(&prefix.expr()?, inputs)?) {
                (ast::UnaryOp::Not, Input::Bool(value)) => Some(Input::Bool(!value)),
                (ast::UnaryOp::Neg, Input::Int(value)) => Some(Input::Int(-value)),
                _ => None,
            }
        }
        ast::Expr::BinExpr(binary) => {
            let left = evaluate(&binary.lhs()?, inputs);
            let right = evaluate(&binary.rhs()?, inputs);
            match binary.op_kind()? {
                ast::BinaryOp::LogicOp(op) => {
                    // Either operand alone decides `&&` when false and `||`
                    // when true, whatever the other one gives.
                    let decides = Input::Bool(op == ast::LogicOp::Or);
                    if left.as_ref() == Some(&decides) || right.as_ref() == Some(&decides) {
                        return Some(decides);
                    }
                    match (left?, right?) {
                        (Input::Bool(_), Input::Bool(_)) => {
                            Some(Input::Bool(op == ast::LogicOp::And))
                        }
                        _ => None,
                    }
                }
                ast::BinaryOp::CmpOp(op) => compare(op, &left?, &right?).map(Input::Bool),
                _ => None,
            }
        }
        ast::Expr::CallExpr(call) => {
            let mut arguments = call.arg_list()?.args();
            let argument = arguments.next()?;
            match evaluate(&argument, inputs)? {
                value @ Input::Text(_)
                    if arguments.next().is_none()
                        && call.expr()?.syntax().text() == "String::from" =>
                {
                    Some(value)
                }
                _ => None,
            }
        }
        ast::Expr::MethodCallExpr(call) => {
            let receiver = evaluate(&call.receiver()?, inputs)?;
            let name = call.name_ref()?.text().to_string();
            let mut arguments = call.arg_list()?.args();
            let argument = arguments.next();
            if arguments.next().is_some() {
                return None;
            }
            let argument = match argument {
                Some(argument) => Some(evaluate(&argument, inputs)?),
                None => None,
            };
            method(&name, receiver, argument)
        }
        _ => None,
    }
}

fn method(name: &str, receiver: Input, argument: Option<Input>) -> Option<Input> {
    let Input::Text(text) = &receiver else {
        return None;
    };
    let needle = match argument {
        None => None,
        Some(Input::Text(needle)) => Some(needle),
        Some(Input::Char(needle)) => Some(needle.to_string()),
        Some(_) => return None,
    };
    match (name, needle) {
        ("to_string" | "to_owned" | "into" | "as_str", None) => Some(receiver),
        ("trim", None) => Some(Input::Text(text.trim().to_string())),
        ("len", None) => Some(Input::Int(i128::try_from(text.len()).ok()?)),
        ("is_empty", None) => Some(Input::Bool(text.is_empty())),
        ("starts_with", Some(needle)) => Some(Input::Bool(text.starts_with(&needle))),
        ("ends_with", Some(needle)) => Some(Input::Bool(text.ends_with(&needle))),
        ("contains", Some(needle)) => Some(Input::Bool(text.contains(&needle))),
        _ => None,
    }
}

fn compare(op: ast::CmpOp, left: &Input, right: &Input) -> Option<bool> {
    let order = match (left, right) {
        (Input::Int(left), Input::Int(right)) => left.cmp(right),
        (Input::Text(left), Input::Text(right)) => left.cmp(right),
        (Input::Bool(left), Input::Bool(right)) => left.cmp(right),
        (Input::Char(left), Input::Char(right)) => left.cmp(right),
        _ => return None,
    };
    Some(match op {
        ast::CmpOp::Eq { negated } => order.is_eq() != negated,
        ast::CmpOp::Ord { ordering, strict } => match ordering {
            ast::Ordering::Less => order.is_lt() || (!strict && order.is_eq()),
            ast::Ordering::Greater => order.is_gt() || (!strict && order.is_eq()),
        },
    })
}
