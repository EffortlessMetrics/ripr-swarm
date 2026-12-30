//! #21662, #21675, #21680: calls that hand their values to a closure or to a
//! named function: `map(|n| n + 2)`, `fold(0, |sum, n| sum + n)`,
//! `map(ToString::to_string)`.

use super::body_owner::{container_method, standard_constructor};
use super::float::Width;
use super::patterns::Bound;
use super::std_values::{as_ordering, method};
use super::{BTreeMap, Operand, Reading, Scope, Version, integer, is_attributed, method_value};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasArgList, HasName},
};
use std::cmp::Ordering;

/// What a call runs on each value.
pub(super) enum Applied {
    /// `|a, &(b, _)| ..`
    Closure(Vec<ast::Pat>, ast::Expr),
    /// `i32::max`, `Some`, `str::len`.
    Named(String),
}

impl Applied {
    pub(super) fn read(expr: &ast::Expr) -> Option<Self> {
        match expr {
            ast::Expr::ClosureExpr(closure) => {
                if closure.async_token().is_some() || is_attributed(closure.syntax()) {
                    return None;
                }
                let patterns = match closure.param_list() {
                    Some(list) => list
                        .params()
                        .map(|parameter| parameter.pat())
                        .collect::<Option<_>>()?,
                    None => Vec::new(),
                };
                Some(Self::Closure(patterns, closure.body()?))
            }
            ast::Expr::PathExpr(path) => {
                let text = path.syntax().text().to_string();
                let is_function = matches!(text.as_str(), "Some" | "Ok" | "Err")
                    || text.rsplit_once("::").is_some_and(|(scope, name)| {
                        name.starts_with(|first: char| first.is_ascii_lowercase())
                            // `Item::total` of a type of the file.
                            && (is_standard(scope)
                                || scope.starts_with(|first: char| first.is_ascii_uppercase()))
                    });
                is_function.then_some(Self::Named(text))
            }
            _ => None,
        }
    }

    /// `|| 5`
    pub(super) fn reads_nothing(&self) -> bool {
        matches!(self, Self::Closure(patterns, ast::Expr::Literal(_)) if patterns.is_empty())
    }

    /// The result for `given`. A name a pattern binds is one of the closure.
    pub(super) fn at(
        &self,
        reading: &Reading<'_>,
        version: Version,
        names: &BTreeMap<String, Operand>,
        depth: usize,
        given: &[Operand],
    ) -> Option<Operand> {
        match self {
            Self::Closure(patterns, body) => {
                if patterns.len() != given.len() {
                    return None;
                }
                let mut bound = Bound::new();
                for (pattern, value) in patterns.iter().zip(given) {
                    if !reading.takes(pattern, value, &mut bound)? {
                        return None;
                    }
                }
                let mut names = names.clone();
                names.extend(bound);
                // `?` and `return` leave the closure, not the function.
                reading
                    .eval(body, version, Scope::Owner(&names), depth + 1)
                    .or_else(|| reading.exits.left())
            }
            Self::Named(path) => {
                if let Some(value) = standard_constructor(path, given) {
                    return Some(value);
                }
                if let ("Some", [held]) = (path.as_str(), given) {
                    return Some(Operand::Maybe(Some(Box::new(held.clone()))));
                }
                let (receiver, rest) = given.split_first()?;
                let (scope, name) = path.rsplit_once("::")?;
                if let Some(value) = reading.of_method(receiver, name, version, rest) {
                    return value;
                }
                if !is_standard(scope) {
                    return None;
                }
                // `fold(0.0, f64::max)` starts from an `f64`.
                if let (Operand::Float(value), Some(width)) = (receiver, Width::named(scope)) {
                    return value.held(width)?.method(name, rest);
                }
                container_method(name, receiver, rest)
                    .or_else(|| method_value(name, receiver.clone(), rest))
                    .or_else(|| method(name, receiver, rest))
            }
        }
    }
}

/// Whether `scope::name` is a function of the standard library.
fn is_standard(scope: &str) -> bool {
    super::Scalar::named(scope).is_some()
        || matches!(
            scope,
            "ToString"
                | "ToOwned"
                | "Clone"
                | "String"
                | "str"
                | "char"
                | "Option"
                | "Result"
                | "Vec"
                | "f64"
                | "f32"
        )
}

/// `receiver.method(plain, function)`: the methods that std gives an iterator,
/// an `Option`, a `Result` or a `bool` and that run a function. `at` runs it.
pub(super) fn applied(
    name: &str,
    receiver: &Operand,
    plain: &[Operand],
    at: &dyn Fn(&[Operand]) -> Option<Operand>,
) -> Option<Operand> {
    let one = |value: &Operand| at(std::slice::from_ref(value));
    let holds = |value: &Operand| match one(value)? {
        Operand::Bool(holds) => Some(holds),
        _ => None,
    };
    let some = |value: Operand| Some(Operand::Maybe(Some(Box::new(value))));
    let none = || Some(Operand::Maybe(None));
    if let Operand::Vector(values) = receiver {
        return over_a_list(name, values, plain, at);
    }
    if !plain.is_empty() {
        return match (name, receiver, plain) {
            ("map_or", Operand::Maybe(Some(value)) | Operand::Outcome(Ok(value)), [_]) => {
                one(value)
            }
            (
                "map_or",
                Operand::Maybe(None) | Operand::Empty(_) | Operand::Outcome(Err(_)),
                [other],
            ) => Some(other.clone()),
            _ => None,
        };
    }
    match (name, receiver) {
        ("then", Operand::Bool(true)) => some(at(&[])?),
        ("then", Operand::Bool(false)) => none(),
        ("then_with", Operand::Path(_)) => match as_ordering(receiver)? {
            Ordering::Equal => at(&[]),
            _ => Some(receiver.clone()),
        },
        ("map", Operand::Maybe(Some(value))) => some(one(value)?),
        ("map" | "and_then" | "filter", Operand::Maybe(None) | Operand::Empty(_)) => none(),
        ("filter", Operand::Maybe(Some(value))) => {
            if holds(value)? {
                Some(receiver.clone())
            } else {
                none()
            }
        }
        ("and_then", Operand::Maybe(Some(value)) | Operand::Outcome(Ok(value)))
        | ("unwrap_or_else" | "or_else", Operand::Outcome(Err(value))) => one(value),
        ("unwrap_or_else" | "or_else", Operand::Maybe(None) | Operand::Empty(_)) => at(&[]),
        ("ok_or_else", Operand::Maybe(None) | Operand::Empty(_)) => {
            Some(Operand::Outcome(Err(Box::new(at(&[])?))))
        }
        ("ok_or_else", Operand::Maybe(Some(value))) => Some(Operand::Outcome(Ok(value.clone()))),
        ("map", Operand::Outcome(Ok(value))) => Some(Operand::Outcome(Ok(Box::new(one(value)?)))),
        ("map_err", Operand::Outcome(Err(value))) => {
            Some(Operand::Outcome(Err(Box::new(one(value)?))))
        }
        ("map" | "and_then", Operand::Outcome(Err(_)))
        | ("map_err" | "or_else", Operand::Outcome(Ok(_)))
        | ("or_else", Operand::Maybe(Some(_))) => Some(receiver.clone()),
        ("unwrap_or_else", Operand::Outcome(Ok(value)) | Operand::Maybe(Some(value))) => {
            Some(value.as_ref().clone())
        }
        ("is_some_and", Operand::Maybe(Some(value)))
        | ("is_none_or", Operand::Maybe(Some(value)))
        | ("is_ok_and", Operand::Outcome(Ok(value)))
        | ("is_err_and", Operand::Outcome(Err(value))) => holds(value).map(Operand::Bool),
        ("is_some_and", Operand::Maybe(None) | Operand::Empty(_))
        | ("is_ok_and", Operand::Outcome(Err(_)))
        | ("is_err_and", Operand::Outcome(Ok(_))) => Some(Operand::Bool(false)),
        ("is_none_or", Operand::Maybe(None) | Operand::Empty(_)) => Some(Operand::Bool(true)),
        // `text.split(|c| ..)`, `text.trim_matches(char::is_numeric)`.
        (_, Operand::Text(text)) => {
            over_a_text(name, text, &|letter| holds(&Operand::Text(letter.into())))
        }
        _ => None,
    }
}

fn over_a_list(
    name: &str,
    values: &[Operand],
    plain: &[Operand],
    at: &dyn Fn(&[Operand]) -> Option<Operand>,
) -> Option<Operand> {
    let one = |value: &Operand| at(std::slice::from_ref(value));
    let holds = |value: &Operand| match one(value)? {
        Operand::Bool(holds) => Some(holds),
        _ => None,
    };
    let maybe = |value: Option<Operand>| Some(Operand::Maybe(value.map(Box::new)));
    let position = |at: usize| integer(i128::try_from(at).ok()?, Some("usize"));
    if let ("fold", [start]) = (name, plain) {
        return values
            .iter()
            .try_fold(start.clone(), |held, value| at(&[held, value.clone()]));
    }
    if !plain.is_empty() {
        return None;
    }
    // The number of values from the start on that hold.
    let leading = || {
        for (at, value) in values.iter().enumerate() {
            if !holds(value)? {
                return Some(at);
            }
        }
        Some(values.len())
    };
    // The best value by `order`, the last of equal ones when `last`.
    let best = |order: &dyn Fn(&Operand, &Operand) -> Option<Ordering>, wanted, last: bool| {
        let mut best: Option<&Operand> = None;
        for value in values {
            let better = match best {
                None => true,
                Some(held) => {
                    let order = order(value, held)?;
                    order == wanted || last && order == Ordering::Equal
                }
            };
            if better {
                best = Some(value);
            }
        }
        maybe(best.cloned())
    };
    let by_key =
        |left: &Operand, right: &Operand| super::part_read::order(&one(left)?, &one(right)?);
    let by_both =
        |left: &Operand, right: &Operand| as_ordering(&at(&[left.clone(), right.clone()])?);
    match name {
        "map" => values
            .iter()
            .map(one)
            .collect::<Option<_>>()
            .map(Operand::Vector),
        "filter" | "partition" => {
            let mut kept = Vec::new();
            let mut left = Vec::new();
            for value in values {
                if holds(value)? {
                    kept.push(value.clone());
                } else {
                    left.push(value.clone());
                }
            }
            Some(if name == "filter" {
                Operand::Vector(kept)
            } else {
                Operand::List(vec![Operand::Vector(kept), Operand::Vector(left)])
            })
        }
        // Both stop at the first value that settles them.
        "any" | "all" => {
            for value in values {
                if holds(value)? == (name == "any") {
                    return Some(Operand::Bool(name == "any"));
                }
            }
            Some(Operand::Bool(name == "all"))
        }
        "filter_map" | "flat_map" => {
            let mut all = Vec::new();
            for value in values {
                match one(value)? {
                    Operand::Maybe(Some(value)) => all.push(*value),
                    Operand::Maybe(None) | Operand::Empty(_) => {}
                    Operand::Vector(values) if name == "flat_map" => all.extend(values),
                    _ => return None,
                }
            }
            Some(Operand::Vector(all))
        }
        "find_map" => {
            for value in values {
                match one(value)? {
                    found @ Operand::Maybe(Some(_)) => return Some(found),
                    Operand::Maybe(None) | Operand::Empty(_) => {}
                    _ => return None,
                }
            }
            maybe(None)
        }
        "find" | "position" => {
            for (at, value) in values.iter().enumerate() {
                if holds(value)? {
                    return maybe(Some(if name == "find" {
                        value.clone()
                    } else {
                        position(at)?
                    }));
                }
            }
            maybe(None)
        }
        "take_while" => Some(Operand::Vector(values.get(..leading()?)?.to_vec())),
        "skip_while" => Some(Operand::Vector(values.get(leading()?..)?.to_vec())),
        "reduce" => {
            let Some((first, rest)) = values.split_first() else {
                return maybe(None);
            };
            maybe(Some(
                rest.iter()
                    .try_fold(first.clone(), |held, value| at(&[held, value.clone()]))?,
            ))
        }
        "max_by_key" => best(&by_key, Ordering::Greater, true),
        "min_by_key" => best(&by_key, Ordering::Less, false),
        "max_by" => best(&by_both, Ordering::Greater, true),
        "min_by" => best(&by_both, Ordering::Less, false),
        "is_sorted_by_key" => {
            for pair in values.windows(2) {
                let [left, right] = pair else { return None };
                if by_key(left, right)? == Ordering::Greater {
                    return Some(Operand::Bool(false));
                }
            }
            Some(Operand::Bool(true))
        }
        _ => None,
    }
}

/// The methods of a text that ask about each of its letters.
pub(super) fn over_a_text(
    name: &str,
    text: &str,
    holds: &dyn Fn(char) -> Option<bool>,
) -> Option<Operand> {
    let kept = text.chars().map(holds).collect::<Option<Vec<bool>>>()?;
    let mut parts = vec![String::new()];
    for (letter, is_cut) in text.chars().zip(&kept) {
        if *is_cut {
            parts.push(String::new());
        } else {
            parts.last_mut()?.push(letter);
        }
    }
    let from = kept.iter().take_while(|holds| **holds).count();
    let to = kept.iter().rev().take_while(|holds| **holds).count();
    let part = |from: usize, to: usize| {
        let length = kept.len().saturating_sub(from).saturating_sub(to);
        Some(Operand::Text(
            text.chars().skip(from).take(length).collect(),
        ))
    };
    match name {
        "split" => Some(Operand::Vector(
            parts.into_iter().map(Operand::Text).collect(),
        )),
        "contains" => Some(Operand::Bool(kept.contains(&true))),
        "starts_with" => Some(Operand::Bool(kept.first() == Some(&true))),
        "ends_with" => Some(Operand::Bool(kept.last() == Some(&true))),
        "trim_start_matches" => part(from, 0),
        "trim_end_matches" => part(0, to),
        "trim_matches" => part(from, to),
        "find" => {
            let at = kept.iter().position(|holds| *holds);
            let at = at.map(|at| text.chars().take(at).map(char::len_utf8).sum::<usize>());
            Some(Operand::Maybe(match at {
                Some(at) => Some(Box::new(integer(i128::try_from(at).ok()?, Some("usize"))?)),
                None => None,
            }))
        }
        _ => None,
    }
}

/// `let g = |x| x + 2;` for the call `g(..)`: the closure held in a local of a
/// block around the call. `None` when a name it may capture is bound again.
pub(super) fn held_closure(call: &ast::CallExpr, name: &str) -> Option<Applied> {
    let mut found = None;
    let function = call.syntax().ancestors().find_map(ast::Fn::cast)?;
    let mut bound = BTreeMap::new();
    for pattern in function
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
    {
        *bound
            .entry(pattern.name()?.text().to_string())
            .or_insert(0usize) += 1;
    }
    for binding in call
        .syntax()
        .ancestors()
        .filter_map(ast::StmtList::cast)
        .flat_map(|list| list.statements())
        .filter_map(|statement| match statement {
            ast::Stmt::LetStmt(binding) => Some(binding),
            _ => None,
        })
    {
        if let (Some(ast::Pat::IdentPat(pattern)), Some(ast::Expr::ClosureExpr(closure))) =
            (binding.pat(), binding.initializer())
            && pattern.name()?.text() == name
            && binding.syntax().text_range().end() <= call.syntax().text_range().start()
        {
            found = Some(closure);
        }
    }
    let closure = found?;
    let assigns = function
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .any(|written| matches!(written.op_kind(), Some(ast::BinaryOp::Assignment { .. })));
    let is_settled = bound.get(name) == Some(&1)
        && !assigns
        && closure
            .syntax()
            .descendants()
            .filter_map(ast::NameRef::cast)
            .all(|read| bound.get(read.text()).is_none_or(|times| *times == 1));
    is_settled
        .then(|| Applied::read(&ast::Expr::ClosureExpr(closure)))
        .flatten()
}

/// The arguments of `call` that are values, and the function its last one is.
pub(super) fn function_argument(call: &ast::MethodCallExpr) -> Option<(Vec<ast::Expr>, Applied)> {
    let mut arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
    let last = Applied::read(&arguments.pop()?)?;
    Some((arguments, last))
}
