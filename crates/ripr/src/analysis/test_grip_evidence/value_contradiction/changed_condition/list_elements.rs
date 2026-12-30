//! A changed condition over the elements of a list parameter:
//! `v.iter().filter(|x| **x > 5).count()`, or a loop over `v` that counts,
//! collects or returns under one `if`.
//!
//! The condition reads one element, so it is judged at each element that the
//! call's list spells, and the answers are combined as the function does.

use super::super::operand_change::a_known_result_shows_change;
use super::{ChangedCondition, INTEGER_SUFFIXES};
use crate::analysis::facts::TestFact as TestSummary;
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, TextRange, ast,
    ast::{HasArgList, HasGenericParams, HasLoopBody, HasName},
};

/// What the function returns, given which elements the condition accepts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// How many are accepted.
    Number,
    /// A list with one entry for each accepted element.
    List,
    /// Whether one is accepted.
    Any,
    /// Whether all are accepted.
    All,
    /// Where the first accepted one stands.
    First,
}

impl Outcome {
    /// What the function returns, as source text, when the condition accepts
    /// the `accepted` ones of its elements. `ty` is its return type.
    fn result(self, accepted: &[bool], ty: &str, kept: impl Fn(usize) -> String) -> String {
        let count = accepted.iter().filter(|accepted| **accepted).count();
        match self {
            Self::Number if INTEGER_SUFFIXES.contains(&ty) => format!("{count}{ty}"),
            Self::Number => count.to_string(),
            Self::List => {
                let kept = (0..accepted.len())
                    .filter(|at| accepted.get(*at) == Some(&true))
                    .map(kept)
                    .collect::<Vec<_>>();
                format!("vec![{}]", kept.join(", "))
            }
            Self::Any => (count > 0).to_string(),
            Self::All => (count == accepted.len()).to_string(),
            Self::First => accepted
                .iter()
                .position(|accepted| *accepted)
                .map_or_else(|| "None".to_string(), |at| format!("Some({at}usize)")),
        }
    }
}

/// The condition of a function over one of its list parameters.
struct ElementCondition {
    list: String,
    element: String,
    condition: TextRange,
    outcome: Outcome,
    /// Whether a list holds the accepted elements themselves.
    keeps_elements: bool,
}

/// Whether `current` and `baseline`, which differ only in that condition,
/// return values that an assertion of `test` on the call with `arguments` tells
/// apart, in a row of a table: `f(&[6, 5])[0]` is 6 for `[6]` and `[6, 5]`.
/// `None` when either is another kind of function or anything is not
/// read.
pub(super) fn separates_at(
    name: &str,
    (current, baseline): (&str, &str),
    test: &TestSummary,
    (arguments, by_path): (&[String], bool),
    rebind_a_read_name: &dyn Fn(bool) -> bool,
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
    let (new, old) = (read(current)?, read(baseline)?);
    let around = |text: &str, condition: TextRange| {
        let before = text.get(..usize::from(condition.start()))?;
        let after = text.get(usize::from(condition.end())..)?;
        Some((before.to_string(), after.to_string()))
    };
    if around(current, new.condition)? != around(baseline, old.condition)? {
        return None;
    }
    let of_element = |text: &str, read: &ElementCondition| {
        let start = usize::from(read.condition.start());
        let condition = text.get(start..usize::from(read.condition.end()))?;
        without_derefs(condition, &read.element)
    };
    let (new_condition, old_condition) = (of_element(current, &new)?, of_element(baseline, &old)?);
    let (position, owner) = with_element_parameter(current, &new)?;
    let change = ChangedCondition::over(&owner, (&new_condition, &old_condition), index, constant)?;
    let ty = owner_of(current)?
        .ret_type()?
        .ty()?
        .syntax()
        .text()
        .to_string();
    let mut separates = false;
    for run in super::runs_of(test, arguments)? {
        let mut answers = (Vec::new(), Vec::new());
        let elements = elements_of(run.get(position)?)?;
        for element in &elements {
            let mut with_element = run.clone();
            with_element.push(element.clone());
            let (new, old) = change.answers(&with_element)?;
            answers.0.push(new);
            answers.1.push(old);
        }
        // Where the list holds something else, only its length is known.
        let shows = |known: bool| {
            let kept = |at: usize| match elements.get(at) {
                Some(element) if known => element.clone(),
                _ => "()".to_string(),
            };
            let results =
                [&answers.0, &answers.1].map(|accepted| new.outcome.result(accepted, &ty, kept));
            let [current, baseline] = &results;
            a_known_result_shows_change(
                name,
                (current, baseline),
                test,
                (arguments, by_path),
                rebind_a_read_name,
            )
        };
        separates |= shows(false) || (new.keeps_elements && shows(true));
    }
    Some(separates)
}

/// What `function` returns when it is one loop that counts or collects the
/// elements for which `condition` holds, or one chain over them.
pub(in crate::analysis) fn list_result_of_condition(
    function: &str,
    condition: &str,
) -> Option<String> {
    let found = read(function)?;
    let own = usize::from(found.condition.start())..usize::from(found.condition.end());
    if function.get(own)? != condition {
        return None;
    }
    let body = owner_of(function)?.body()?;
    let tail = body.tail_expr()?;
    // A loop that returns early has its own exit to name.
    let whole = body.stmt_list()?.statements().next().is_none();
    (whole || matches!(found.outcome, Outcome::Number | Outcome::List))
        .then(|| tail.syntax().text().to_string())
}

fn owner_of(function: &str) -> Option<ast::Fn> {
    parse_clean_source_file_memoized(function)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
}

fn read(function: &str) -> Option<ElementCondition> {
    let owner = owner_of(function)?;
    let returns_vec = owner
        .ret_type()
        .and_then(|returned| returned.ty())
        .is_some_and(|ty| ty.syntax().text().to_string().starts_with("Vec<"));
    let body = owner.body()?;
    let statements = body.stmt_list()?.statements().collect::<Vec<_>>();
    let tail = body.tail_expr()?;
    if statements.is_empty() {
        read_chain(&tail, returns_vec)
    } else {
        read_loop(&statements, &tail)
    }
}

/// `v.iter().any(|x| C)`, `.all(..)`, `.position(..)`, and
/// `v.iter().filter(|x| C).count()` or `.collect()`.
fn read_chain(tail: &ast::Expr, returns_vec: bool) -> Option<ElementCondition> {
    let ast::Expr::MethodCallExpr(last) = tail else {
        return None;
    };
    let mut keeps_elements = false;
    let method = |call: &ast::MethodCallExpr| Some(call.name_ref()?.text().to_string());
    let (call, outcome) = match method(last)?.as_str() {
        "any" => (last.clone(), Outcome::Any),
        "all" => (last.clone(), Outcome::All),
        "position" => (last.clone(), Outcome::First),
        "count" | "collect" if last.arg_list()?.args().next().is_none() => {
            // A `Vec` keeps every element, as a set would not.
            if method(last)? == "collect" && !returns_vec {
                return None;
            }
            let outcome = if method(last)? == "collect" {
                keeps_elements = true;
                Outcome::List
            } else {
                Outcome::Number
            };
            let mut from = last.receiver()?;
            loop {
                let ast::Expr::MethodCallExpr(call) = from else {
                    return None;
                };
                match method(&call)?.as_str() {
                    "filter" => break (call, outcome),
                    "copied" | "cloned" => from = call.receiver()?,
                    "map" => {
                        keeps_elements = false;
                        from = call.receiver()?;
                    }
                    _ => return None,
                }
            }
        }
        _ => return None,
    };
    let mut arguments = call.arg_list()?.args();
    let (Some(ast::Expr::ClosureExpr(closure)), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    let mut parameters = closure.param_list()?.params();
    let (Some(parameter), None) = (parameters.next(), parameters.next()) else {
        return None;
    };
    Some(ElementCondition {
        list: iterated_list(&call.receiver()?)?,
        element: element_name(&parameter.pat()?)?,
        condition: closure.body()?.syntax().text_range(),
        outcome,
        keeps_elements,
    })
}

/// `for x in v { if C { .. } }` between the start and the result of a count
/// (`n += 1`) or a list (`out.push(..)`), or with `return true` before `false`.
fn read_loop(statements: &[ast::Stmt], tail: &ast::Expr) -> Option<ElementCondition> {
    let (start, repeated) = match statements {
        [ast::Stmt::LetStmt(start), ast::Stmt::ExprStmt(repeated)] => (Some(start), repeated),
        [ast::Stmt::ExprStmt(repeated)] => (None, repeated),
        _ => return None,
    };
    let ast::Expr::ForExpr(repeated) = repeated.expr()? else {
        return None;
    };
    let ast::Expr::IfExpr(branch) = sole_expression(&repeated.loop_body()?)? else {
        return None;
    };
    if branch.else_branch().is_some() || repeated.label().is_some() {
        return None;
    }
    let accepted = sole_expression(&branch.then_branch()?)?;
    let tail = tail.syntax().text().to_string();
    let outcome = match (start, &accepted) {
        (Some(start), accepted) => {
            let Some(ast::Pat::IdentPat(kept)) = start.pat() else {
                return None;
            };
            if kept.name()?.text() != tail {
                return None;
            }
            let start = compact(start.initializer()?.syntax());
            let accepted_text = compact(accepted.syntax());
            let pushes = matches!(accepted, ast::Expr::MethodCallExpr(_))
                && accepted_text.starts_with(&format!("{tail}.push("))
                && matches!(start.as_str(), "Vec::new()" | "vec![]");
            let counts = accepted_text == format!("{tail}+=1") && start.starts_with('0');
            match (pushes, counts) {
                (true, _) => Outcome::List,
                (_, true) => Outcome::Number,
                _ => return None,
            }
        }
        (None, ast::Expr::ReturnExpr(returned)) => {
            let returned = returned.expr()?.syntax().text().to_string();
            match (returned.as_str(), tail.as_str()) {
                ("true", "false") | ("false", "true") => Outcome::Any,
                _ => return None,
            }
        }
        _ => return None,
    };
    let element = element_name(&repeated.pat()?)?;
    let pushed = compact(accepted.syntax());
    let keeps_elements = [format!("({element})"), format!("(*{element})")]
        .iter()
        .any(|kept| pushed == format!("{tail}.push{kept}"));
    Some(ElementCondition {
        list: iterated_list(&repeated.iterable()?)?,
        element,
        condition: branch.condition()?.syntax().text_range(),
        outcome,
        keeps_elements,
    })
}

/// The expression of a block that holds only that one.
fn sole_expression(block: &ast::BlockExpr) -> Option<ast::Expr> {
    let list = block.stmt_list()?;
    let mut statements = list.statements();
    match (statements.next(), statements.next(), list.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(only)), None, None) => only.expr(),
        (None, None, tail) => tail,
        _ => None,
    }
}

fn compact(node: &SyntaxNode) -> String {
    let text = node.text().to_string();
    text.split_whitespace().collect()
}

/// `v` for `v`, `&v`, `v.iter()`, `v.into_iter()` and `v.iter().copied()`.
fn iterated_list(iterated: &ast::Expr) -> Option<String> {
    match iterated {
        ast::Expr::PathExpr(path) => Some(path.path()?.as_single_name_ref()?.text().to_string()),
        ast::Expr::RefExpr(borrow) if borrow.mut_token().is_none() => {
            iterated_list(&borrow.expr()?)
        }
        ast::Expr::MethodCallExpr(call) => {
            let method = call.name_ref()?.text().to_string();
            let passes_on = matches!(method.as_str(), "iter" | "into_iter" | "copied" | "cloned");
            if !passes_on || call.arg_list()?.args().next().is_some() {
                return None;
            }
            iterated_list(&call.receiver()?)
        }
        _ => None,
    }
}

/// `x` for the patterns `x`, `&x` and `&&x`.
fn element_name(pattern: &ast::Pat) -> Option<String> {
    match pattern {
        ast::Pat::IdentPat(name) if name.mut_token().is_none() && name.pat().is_none() => {
            Some(name.name()?.text().to_string())
        }
        ast::Pat::RefPat(borrowed) => element_name(&borrowed.pat()?),
        _ => None,
    }
}

/// `condition` with `*x` and `**x` written as `x`.
fn without_derefs(condition: &str, element: &str) -> Option<String> {
    const BEFORE: &str = "fn f() -> bool { ";
    let source = format!("{BEFORE}{condition} }}");
    let parse = parse_clean_source_file_memoized(&source)?;
    let mut read = condition.to_string();
    let mut derefs = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|path| path.syntax().text() == element)
        .filter_map(|path| {
            let mut whole = path.syntax().clone();
            while let Some(deref) = whole.parent().and_then(ast::PrefixExpr::cast)
                && deref.op_kind() == Some(ast::UnaryOp::Deref)
            {
                whole = deref.syntax().clone();
            }
            (whole != *path.syntax()).then(|| whole.text_range())
        })
        .collect::<Vec<_>>();
    derefs.sort_by_key(|range| std::cmp::Reverse(range.start()));
    for range in derefs {
        let start = usize::from(range.start()).checked_sub(BEFORE.len())?;
        let end = usize::from(range.end()).checked_sub(BEFORE.len())?;
        read.replace_range(start..end, element);
    }
    Some(read)
}

/// Where the list stands among the parameters of `function`, and a function
/// of the same parameters and the element, for the condition to be read in.
fn with_element_parameter(function: &str, read: &ElementCondition) -> Option<(usize, String)> {
    let owner = owner_of(function)?;
    let list = owner.param_list()?;
    if owner.generic_param_list().is_some() || list.self_param().is_some() {
        return None;
    }
    let mut parameters = Vec::new();
    let mut found = None;
    for (position, parameter) in list.params().enumerate() {
        let Some(ast::Pat::IdentPat(name)) = parameter.pat() else {
            return None;
        };
        let name = name.name()?.text().to_string();
        if name == read.element {
            return None;
        }
        if name == read.list {
            found = Some((position, element_type(&parameter.ty()?)?));
        }
        parameters.push(parameter.syntax().text().to_string());
    }
    let (position, ty) = found?;
    parameters.push(format!("{}: {ty}", read.element));
    Some((
        position,
        format!("fn element({}) {{}}", parameters.join(", ")),
    ))
}

/// `T` for `&[T]`, `[T; N]`, `Vec<T>` and `&Vec<T>`.
fn element_type(list: &ast::Type) -> Option<String> {
    let element = match list {
        ast::Type::RefType(borrowed) if borrowed.mut_token().is_none() => {
            return element_type(&borrowed.ty()?);
        }
        ast::Type::SliceType(slice) => slice.ty()?,
        ast::Type::ArrayType(array) => array.ty()?,
        ast::Type::PathType(path) => {
            let text = path.syntax().text().to_string();
            let inside = text.strip_prefix("Vec<")?.strip_suffix('>')?;
            return Some(inside.trim().to_string());
        }
        _ => return None,
    };
    Some(element.syntax().text().to_string())
}

/// The elements that `&[1, 2]`, `vec![1, 2]` or `&vec![]` spells.
fn elements_of(argument: &str) -> Option<Vec<String>> {
    let argument = argument.trim().trim_start_matches('&').trim();
    let list = argument
        .strip_prefix("vec!")
        .map_or(argument, str::trim_start);
    if !list.starts_with('[') {
        return None;
    }
    let source = format!("const LIST: [(); 0] = {list};");
    let parse = parse_clean_source_file_memoized(&source)?;
    let array = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::ArrayExpr::cast)?;
    if array.syntax().text() != list {
        return None;
    }
    let ast::ArrayExprKind::ElementList(elements) = array.kind() else {
        return None;
    };
    Some(
        elements
            .map(|element| element.syntax().text().to_string())
            .collect(),
    )
}

#[cfg(test)]
mod tests;
