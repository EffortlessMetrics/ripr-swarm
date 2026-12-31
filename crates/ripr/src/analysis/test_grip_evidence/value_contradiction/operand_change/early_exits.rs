//! #22892: what a body does on its way out or step by step: `text.parse()?`,
//! `match a { None => return 0, .. }`, `parts.next()?` and `stack.pop()`.

use super::body_owner::{is_iterator_call, place_in};
use super::{BTreeMap, Operand, Reading, Scope, Version, plain_name};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, WalkEvent, ast,
    ast::{HasArgList, HasGenericArgs, HasGenericParams, HasName},
};
use std::cell::RefCell;

/// What reading one expression leaves for the statement that holds it.
#[derive(Default)]
pub(super) struct Exits {
    /// What the function returns when `?` or `return` ends it there.
    left: RefCell<Option<Operand>>,
    /// The value each `next()` or `pop()` of the statement took out.
    taken: RefCell<Vec<(SyntaxNode, Operand)>>,
}

impl Exits {
    /// Nothing an earlier statement left counts for the next one.
    pub(super) fn clear(&self) {
        self.left.take();
    }

    /// The value the function was left with, once.
    pub(super) fn left(&self) -> Option<Operand> {
        self.left.take()
    }

    /// Leave the function with `value`. The expression has no value then.
    pub(super) fn leave(&self, value: Operand) -> Option<Operand> {
        self.left.replace(Some(value));
        None
    }

    pub(super) fn taken(&self, call: &ast::MethodCallExpr) -> Option<Operand> {
        self.taken
            .borrow()
            .iter()
            .find(|(node, _)| node == call.syntax())
            .map(|(_, value)| value.clone())
    }
}

/// `expr?`, with what `expr` gives.
pub(super) fn tried(
    reading: &Reading<'_>,
    question: &ast::TryExpr,
    value: Operand,
) -> Option<Operand> {
    match value {
        Operand::Maybe(Some(value)) | Operand::Outcome(Ok(value)) => Some(*value),
        Operand::Maybe(None) | Operand::Empty(_) => reading.exits.leave(Operand::Maybe(None)),
        Operand::Outcome(Err(error)) => {
            let error = if keeps_its_type(question.syntax(), &error) {
                error
            } else {
                // `From` may make another value of it, the same one each time.
                let held = BTreeMap::from([(String::from("0"), *error)]);
                Box::new(Operand::Record(String::from("?"), held))
            };
            reading.exits.leave(Operand::Outcome(Err(error)))
        }
        _ => None,
    }
}

/// Whether the function around `node` returns errors of the type of `error`.
fn keeps_its_type(node: &SyntaxNode, error: &Operand) -> bool {
    let Some(returned) = returned_type(node).and_then(|ty| type_argument(&ty, 1)) else {
        return false;
    };
    let returned = returned.syntax().text().to_string();
    match error {
        Operand::Text(_) => matches!(returned.as_str(), "String" | "&str" | "&'static str"),
        Operand::Path(name) | Operand::Record(name, _) => {
            *name == returned
                || name
                    .rsplit_once("::")
                    .is_some_and(|(of, _)| of == returned.as_str())
        }
        _ => false,
    }
}

/// The type the function around `node` returns. `None` inside a closure.
fn returned_type(node: &SyntaxNode) -> Option<ast::Type> {
    node.ancestors()
        .find(|node| ast::ClosureExpr::can_cast(node.kind()) || ast::Fn::can_cast(node.kind()))
        .and_then(ast::Fn::cast)?
        .ret_type()?
        .ty()
}

/// The type argument at `position` of `Result<u32, String>`.
fn type_argument(ty: &ast::Type, position: usize) -> Option<ast::Type> {
    let ast::Type::PathType(path) = ty else {
        return None;
    };
    let arguments = path.path()?.segment()?.generic_arg_list()?;
    match arguments.generic_args().nth(position)? {
        ast::GenericArg::TypeArg(of) => of.ty(),
        _ => None,
    }
}

/// The type `text.parse()` gives where the code around it settles that:
/// `let n: u32 = text.parse()?`, `Ok(text.parse()?)` as what the function
/// returns.
pub(super) fn parse_target(call: &ast::MethodCallExpr) -> Option<ast::Type> {
    let mut node = call.syntax().clone();
    // Whether the value is still inside a `Result` or an `Option`.
    let mut held = true;
    let declared = loop {
        let around = node.parent()?;
        if let Some(call) = ast::MethodCallExpr::cast(around.clone()) {
            if call.receiver()?.syntax() != &node {
                return None;
            }
            match call.name_ref()?.text() {
                "unwrap" | "expect" | "unwrap_or" | "unwrap_or_else" | "unwrap_or_default"
                    if held =>
                {
                    held = false;
                }
                "map_err" | "ok" | "ok_or" | "ok_or_else" if held => {}
                _ => return None,
            }
        } else if ast::TryExpr::can_cast(around.kind()) {
            if !held {
                return None;
            }
            held = false;
        } else if let Some(call) = ast::ArgList::cast(around.clone())
            .and_then(|list| list.syntax().parent())
            .and_then(ast::CallExpr::cast)
        {
            if held
                || !matches!(
                    call.expr()?.syntax().text().to_string().as_str(),
                    "Ok" | "Some"
                )
            {
                return None;
            }
            held = true;
            node = call.syntax().clone();
            continue;
        } else if let Some(binding) = ast::LetStmt::cast(around.clone()) {
            break binding.ty()?;
        } else if ast::ReturnExpr::can_cast(around.kind()) {
            break returned_type(&around)?;
        } else if let Some(list) = ast::StmtList::cast(around.clone()) {
            // The tail of the function's own block.
            let block = list.syntax().parent()?;
            if list.tail_expr()?.syntax() != &node || !ast::Fn::can_cast(block.parent()?.kind()) {
                return None;
            }
            break returned_type(&block)?;
        } else if !ast::ParenExpr::can_cast(around.kind()) {
            return None;
        }
        node = around;
    };
    if held {
        type_argument(&declared, 0)
    } else {
        Some(declared)
    }
}

/// Run each `parts.next()` and `stack.pop()` of `expr` before the rest of it:
/// what they take is gone from the place, and their value is kept for the
/// reading of `expr`. One that may not run, or runs more than once, stays
/// unread.
pub(super) fn take_out(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &mut BTreeMap<String, Operand>,
) {
    let mut nodes = expr.syntax().preorder();
    while let Some(event) = nodes.next() {
        // A receiver and the arguments run before their call.
        let node = match event {
            WalkEvent::Enter(node) => {
                if may_not_run(&node) {
                    nodes.skip_subtree();
                }
                continue;
            }
            WalkEvent::Leave(node) => node,
        };
        let Some(call) = ast::MethodCallExpr::cast(node) else {
            continue;
        };
        let mut taken = || {
            if call.generic_arg_list().is_some() {
                return None;
            }
            let arguments = call.arg_list()?.args();
            let given = arguments
                .map(|argument| reading.eval(&argument, version, Scope::Owner(names), 0))
                .collect::<Option<Vec<_>>>();
            let place = call.receiver()?;
            let method = call.name_ref()?.text().to_string();
            let is_iterator = method.starts_with("next") && is_iterator(&place);
            match (place_in(&place, names)?, method.as_str(), given?) {
                (Operand::Keyed(entries), "insert" | "remove", given) => {
                    entries.write(&method, given)
                }
                (Operand::Vector(values), "pop" | "pop_back", given) if given.is_empty() => {
                    Some(Operand::Maybe(values.pop().map(Box::new)))
                }
                (Operand::Vector(values), "remove", given) => match given.as_slice() {
                    [Operand::Int { value: at, .. }] => {
                        let at = usize::try_from(*at).ok().filter(|at| *at < values.len())?;
                        Some(values.remove(at))
                    }
                    _ => None,
                },
                (Operand::Vector(values), "pop_front", given) if given.is_empty() => {
                    let first = (!values.is_empty()).then(|| values.remove(0));
                    Some(Operand::Maybe(first.map(Box::new)))
                }
                (Operand::Vector(values), "next" | "next_back", given)
                    if given.is_empty() && is_iterator =>
                {
                    let value = if method == "next_back" {
                        values.pop()
                    } else {
                        (!values.is_empty()).then(|| values.remove(0))
                    };
                    Some(Operand::Maybe(value.map(Box::new)))
                }
                _ => None,
            }
        };
        if !matches!(
            call.name_ref().as_ref().map(|name| name.text()),
            Some("next" | "next_back" | "pop" | "pop_back" | "pop_front" | "insert" | "remove")
        ) {
            continue;
        }
        let value = taken();
        let mut kept = reading.exits.taken.borrow_mut();
        kept.retain(|(node, _)| node != call.syntax());
        if let Some(value) = value {
            kept.push((call.syntax().clone(), value));
        }
    }
}

/// Whether the function `text` holds a `return` anywhere but in a plain `if`
/// among the statements of its body: in a loop, a `match`, an `if let`, a
/// `let`, a block or an `if` inside another (#22965).
pub(super) fn returns_from_inside(text: &str) -> bool {
    let Some(body) = parse_clean_source_file_memoized(text)
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
        .and_then(|item| item.body()?.stmt_list())
    else {
        return false;
    };
    body.syntax()
        .descendants()
        .filter_map(ast::ReturnExpr::cast)
        .any(|exit| {
            let mut around = exit
                .syntax()
                .ancestors()
                .skip(1)
                .take_while(|node| node != body.syntax())
                .filter(|node| {
                    !ast::ExprStmt::can_cast(node.kind()) && !ast::StmtList::can_cast(node.kind())
                });
            match around.next() {
                // `return` as a statement of the body itself.
                None => false,
                Some(block) if ast::BlockExpr::can_cast(block.kind()) => {
                    let choice = around.next().and_then(ast::IfExpr::cast);
                    !choice.is_some_and(|choice| {
                        choice.condition().is_some_and(|condition| {
                            !condition
                                .syntax()
                                .descendants()
                                .any(|node| ast::LetExpr::can_cast(node.kind()))
                        })
                    }) || around.next().is_some()
                }
                Some(_) => true,
            }
        })
}

/// Whether what is under `node` may be skipped or repeated.
fn may_not_run(node: &SyntaxNode) -> bool {
    use ra_ap_syntax::ast::{BinaryOp, Expr};
    match Expr::cast(node.clone()) {
        Some(
            Expr::ClosureExpr(_)
            | Expr::IfExpr(_)
            | Expr::MatchExpr(_)
            | Expr::BlockExpr(_)
            | Expr::ForExpr(_)
            | Expr::WhileExpr(_)
            | Expr::LoopExpr(_)
            | Expr::MacroExpr(_),
        ) => true,
        Some(Expr::BinExpr(both)) => matches!(both.op_kind(), Some(BinaryOp::LogicOp(_))),
        _ => false,
    }
}

/// Whether `expr` is an iterator of std: a call that gives one, a local bound
/// to such a call, or a parameter declared as one.
pub(super) fn is_iterator(expr: &ast::Expr) -> bool {
    if is_iterator_call(expr) {
        return true;
    }
    let named = || {
        let name = plain_name(expr)?;
        let function = expr.syntax().ancestors().find_map(ast::Fn::cast)?;
        let bindings: Vec<ast::LetStmt> = function
            .syntax()
            .descendants()
            .filter_map(ast::LetStmt::cast)
            .filter(|binding| {
                matches!(binding.pat(), Some(ast::Pat::IdentPat(pat))
                    if pat.name().is_some_and(|bound| bound.text() == name))
            })
            .collect();
        if !bindings.is_empty() {
            return Some(bindings.iter().all(|binding| {
                binding
                    .initializer()
                    .is_some_and(|given| is_iterator_call(&given))
            }));
        }
        let parameter = function.param_list()?.params().find(|parameter| {
            matches!(parameter.pat(), Some(ast::Pat::IdentPat(pat))
                if pat.name().is_some_and(|bound| bound.text() == name))
        })?;
        let ty = parameter.ty()?.syntax().text().to_string();
        let is_bound = |text: &str| text.contains("Iterator<") && !text.contains("IntoIterator<");
        if ty.starts_with("impl ") {
            return Some(is_bound(&ty));
        }
        let of_a_parameter = function
            .generic_param_list()
            .into_iter()
            .flat_map(|list| list.generic_params())
            .any(|of| {
                let of = of.syntax().text().to_string();
                of.split_once(':')
                    .is_some_and(|(of, bounds)| of.trim() == ty && is_bound(bounds))
            });
        let of_a_where = function
            .where_clause()
            .into_iter()
            .flat_map(|clause| clause.predicates())
            .any(|of| {
                let of = of.syntax().text().to_string();
                of.split_once(':')
                    .is_some_and(|(of, bounds)| of.trim() == ty && is_bound(bounds))
            });
        Some(of_a_parameter || of_a_where)
    };
    named() == Some(true)
}

/// `T` of the bound `Iterator<Item = T>` or `IntoIterator<Item = T>`.
pub(super) fn item_of(bound: &ast::TypeBound) -> Option<ast::Type> {
    let ast::Type::PathType(path) = bound.ty()? else {
        return None;
    };
    let segment = path.path()?.segment()?;
    if !matches!(
        segment.name_ref()?.text(),
        "Iterator" | "IntoIterator" | "DoubleEndedIterator" | "ExactSizeIterator"
    ) {
        return None;
    }
    let mut arguments = segment.generic_arg_list()?.generic_args();
    match (arguments.next()?, arguments.next()) {
        (ast::GenericArg::AssocTypeArg(of), None) if of.name_ref()?.text() == "Item" => of.ty(),
        _ => None,
    }
}

/// Whether a value of `scope` can leave the function that is read.
pub(super) fn may_leave(reading: &Reading<'_>, scope: Scope<'_>) -> bool {
    matches!(scope, Scope::Owner(_)) && reading.body_owner.is_some()
}
