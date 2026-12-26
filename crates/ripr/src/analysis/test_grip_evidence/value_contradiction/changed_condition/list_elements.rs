//! A changed condition over the elements of a list parameter:
//! `v.iter().filter(|x| **x > 5).count()`, or a loop over `v` that counts,
//! collects or returns under one `if`.
//!
//! The condition reads one element, so it is judged at each element that the
//! call's list spells, and the answers are combined as the function does.

use super::super::{assertion_operands, equality_assertion_shape, let_initializer};
use super::{ChangedCondition, owner_calls};
use crate::analysis::extract::mask_comments_and_strings;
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
    fn differs(self, new: &[bool], old: &[bool]) -> bool {
        let number = |answers: &[bool]| answers.iter().filter(|accepted| **accepted).count();
        match self {
            Self::Number | Self::List => number(new) != number(old),
            Self::Any => new.contains(&true) != old.contains(&true),
            Self::All => new.contains(&false) != old.contains(&false),
            Self::First => {
                let first = |answers: &[bool]| answers.iter().position(|accepted| *accepted);
                first(new) != first(old)
            }
        }
    }

    /// The methods that leave a difference in the result visible, when a test
    /// may read only a part of the result: `f(&[6, 5])[0]` is 6 for `[6]` and
    /// for `[6, 5]`. `None` when an assertion on the call reads all of it.
    fn whole_reads(self) -> Option<&'static [&'static str]> {
        match self {
            Self::List => Some(&[".len()"]),
            Self::First => Some(&[".unwrap()"]),
            Self::Number | Self::Any | Self::All => None,
        }
    }
}

/// The condition of a function over one of its list parameters.
struct ElementCondition {
    list: String,
    element: String,
    condition: TextRange,
    outcome: Outcome,
}

/// Whether `current` and `baseline`, which differ only in that condition,
/// return different values for the `arguments` that `test` passes, in a row of
/// a table. `None` when either is another kind of function or anything is not
/// read.
pub(super) fn separates_at(
    name: &str,
    (current, baseline): (&str, &str),
    test: &TestSummary,
    arguments: &[String],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
    let (new, old) = (read(current)?, read(baseline)?);
    if let Some(reads) = new.outcome.whole_reads()
        && !compares_whole_result(test, name, arguments, reads)
    {
        return None;
    }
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
    let mut separates = false;
    for run in super::runs_of(test, arguments)? {
        let mut answers = (Vec::new(), Vec::new());
        for element in elements_of(run.get(position)?)? {
            let mut with_element = run.clone();
            with_element.push(element);
            let (new, old) = change.answers(&with_element)?;
            answers.0.push(new);
            answers.1.push(old);
        }
        separates |= new.outcome.differs(&answers.0, &answers.1);
    }
    Some(separates)
}

/// Whether an equality of `test` compares all that the call of `name` with
/// these `arguments` returned, itself or in a local that is not `mut`, or what
/// one of `reads` gives of it. An index, `first()`, `is_empty()` or a further
/// chain may read a part that both versions share.
fn compares_whole_result(
    test: &TestSummary,
    name: &str,
    arguments: &[String],
    reads: &[&str],
) -> bool {
    let body = test.body.as_str();
    test.assertions.iter().any(|assertion| {
        let text = assertion.text.as_str();
        if equality_assertion_shape(text).is_some_and(|(inequality, _)| inequality) {
            return false;
        }
        assertion_operands(text, body).iter().any(|operand| {
            let written = operand.text.trim().trim_start_matches('&').trim();
            let whole = reads
                .iter()
                .find_map(|read| written.strip_suffix(read))
                .unwrap_or(written)
                .trim();
            let local = operand.binding.as_deref().unwrap_or(whole);
            if binds_mutably(body, local) {
                return false;
            }
            let bound = let_initializer(body, whole, text);
            is_call_with(bound.as_deref().unwrap_or(whole), name, arguments)
        })
    })
}

/// Whether `body` declares `local` as `mut`, so that it may have changed since.
fn binds_mutably(body: &str, local: &str) -> bool {
    mask_comments_and_strings(body)
        .split("mut ")
        .skip(1)
        .any(|after| {
            after.trim_start().strip_prefix(local).is_some_and(|rest| {
                !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
        })
}

/// Whether `written` is one call of `name` with `arguments`, a path before the
/// name aside.
fn is_call_with(written: &str, name: &str, arguments: &[String]) -> bool {
    let written = written.trim();
    let Some(calls) = owner_calls(written, name) else {
        return false;
    };
    let [(_, read)] = calls.as_slice() else {
        return false;
    };
    let Some((path, call)) = written
        .find(&format!("{name}("))
        .and_then(|at| written.split_at_checked(at))
    else {
        return false;
    };
    read == arguments
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
        && super::super::super::delimited_contents_at(call, name.len())
            .is_some_and(|inside| name.len() + inside.len() + 2 == call.len())
}

/// The local that `function` returns when it is one loop that counts or
/// collects the elements for which `condition` holds.
pub(in crate::analysis) fn loop_result_of_condition(
    function: &str,
    condition: &str,
) -> Option<String> {
    let found = read(function)?;
    let own = usize::from(found.condition.start())..usize::from(found.condition.end());
    if !matches!(found.outcome, Outcome::Number | Outcome::List) || function.get(own)? != condition
    {
        return None;
    }
    let ast::Expr::PathExpr(result) = owner_of(function)?.body()?.tail_expr()? else {
        return None;
    };
    Some(result.syntax().text().to_string())
}

fn owner_of(function: &str) -> Option<ast::Fn> {
    parse_clean_source_file_memoized(function)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
}

fn read(function: &str) -> Option<ElementCondition> {
    let body = owner_of(function)?.body()?;
    let statements = body.stmt_list()?.statements().collect::<Vec<_>>();
    let tail = body.tail_expr()?;
    if statements.is_empty() {
        read_chain(&tail)
    } else {
        read_loop(&statements, &tail)
    }
}

/// `v.iter().any(|x| C)`, `.all(..)`, `.position(..)`, and
/// `v.iter().filter(|x| C).count()`.
fn read_chain(tail: &ast::Expr) -> Option<ElementCondition> {
    let ast::Expr::MethodCallExpr(last) = tail else {
        return None;
    };
    let method = |call: &ast::MethodCallExpr| Some(call.name_ref()?.text().to_string());
    let (call, outcome) = match method(last)?.as_str() {
        "any" => (last.clone(), Outcome::Any),
        "all" => (last.clone(), Outcome::All),
        "position" => (last.clone(), Outcome::First),
        "count" if last.arg_list()?.args().next().is_none() => {
            let ast::Expr::MethodCallExpr(filter) = last.receiver()? else {
                return None;
            };
            if method(&filter)? != "filter" {
                return None;
            }
            (filter, Outcome::Number)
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
    Some(ElementCondition {
        list: iterated_list(&repeated.iterable()?)?,
        element: element_name(&repeated.pat()?)?,
        condition: branch.condition()?.syntax().text_range(),
        outcome,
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
