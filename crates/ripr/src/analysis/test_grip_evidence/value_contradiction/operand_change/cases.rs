//! #21474: a test that hands its inputs to a check, one case at a time.
//!
//! ```text
//! fn check(n: i64, want: bool) { assert_eq!(fizz(n), want); }
//! #[test] fn a() { check(12, true); }
//! #[test] fn b() { for (x, want) in [(5, 5), (3, 3)] { assert_eq!(limit(x), want); } }
//! ```
//!
//! The assertion names `n`, `x` and `want`, which have a value only per call
//! or per row. So the test is written out once for each of them, with the
//! values bound by `let`, and an assertion hides a change only when it does so
//! in every case. A test that cannot be written out in full keeps its reading.

use super::body_owner::bracketed;
use super::{let_initializer_at, names_a_cfg, parse_operand, plain_name};
use crate::analysis::facts::{FactSlice, FunctionSummary, SourceText, TestFact as TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::analysis::value_resolution::test_has_one_immutable_let_before;
use ra_ap_syntax::{
    AstNode, SyntaxNode, TextRange, ast,
    ast::{HasArgList, HasGenericParams, HasLoopBody, HasName},
};

/// How many cases one test is written out to.
const MAX_CASES: usize = 64;
/// How deep a check may call a check or hold a table.
const MAX_NESTING: usize = 4;

/// A test written out case by case.
pub(in crate::analysis) struct TestCases {
    pub(in crate::analysis) tests: Vec<TestSummary>,
    /// The checks whose every call in the test is written out.
    pub(in crate::analysis) checks: Vec<String>,
}

impl TestCases {
    /// `test` written out. `functions` are those of its file. `None` when it
    /// has no such check or table, or holds one that is not read.
    pub(in crate::analysis) fn of(
        test: &TestSummary,
        functions: FactSlice<'_, FunctionSummary>,
    ) -> Option<Self> {
        let mut checks: Vec<&FunctionSummary> = Vec::new();
        for assertion in &test.assertions {
            // An assertion a check lends stands outside the test.
            if (test.start_line..=test.end_line).contains(&assertion.line)
                || checks.iter().any(|check| holds_line(check, assertion.line))
            {
                continue;
            }
            let check = functions
                .iter()
                .find(|function| holds_line(function, assertion.line))?;
            if functions
                .iter()
                .filter(|function| function.name == check.name)
                .count()
                != 1
            {
                return None;
            }
            checks.push(check);
        }
        if checks.is_empty() && !test.body.as_str().contains("for ") {
            return None;
        }
        let mut bodies = Vec::new();
        write_out(test.body.as_str(), &checks, 0, &mut bodies)?;
        if bodies.len() < 2 {
            return None;
        }
        let tests: Vec<TestSummary> = bodies
            .into_iter()
            .map(|body| {
                let mut case = test.clone();
                case.assertions
                    .retain(|assertion| body.contains(assertion.text.trim()));
                case.body = SourceText::owned(body);
                case
            })
            .collect();
        // An assertion that is in no case is one this reading lost.
        test.assertions
            .iter()
            .all(|assertion| tests.iter().any(|case| case.assertions.contains(assertion)))
            .then(|| Self {
                tests,
                checks: checks.iter().map(|check| check.name.clone()).collect(),
            })
    }
}

fn holds_line(function: &FunctionSummary, line: usize) -> bool {
    (function.start_line..=function.end_line).contains(&line)
}

/// Push `body` without its checks and tables, then `body` with each call and
/// each row written in the place of its statement.
fn write_out(
    body: &str,
    checks: &[&FunctionSummary],
    nesting: usize,
    bodies: &mut Vec<String>,
) -> Option<()> {
    if nesting > MAX_NESTING || names_a_cfg(body) {
        return None;
    }
    let parse = parse_clean_source_file_memoized(body)?;
    let block = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?
        .stmt_list()?;
    // The place of each statement, and what stands there in each of its cases.
    let mut places: Vec<(TextRange, Vec<String>)> = Vec::new();
    let statements = block
        .statements()
        .filter_map(|statement| match statement {
            ast::Stmt::ExprStmt(statement) => {
                Some((statement.syntax().text_range(), statement.expr()?))
            }
            _ => None,
        })
        .chain(
            block
                .tail_expr()
                .map(|tail| (tail.syntax().text_range(), tail)),
        );
    for (range, statement) in statements {
        let cases = match &statement {
            ast::Expr::ForExpr(table) => rows(table, body),
            ast::Expr::CallExpr(call) => {
                let name = call.expr().as_ref().and_then(plain_name);
                match checks
                    .iter()
                    .find(|check| Some(&check.name) == name.as_ref())
                {
                    Some(check) => Some(vec![called(call, check)?]),
                    None => None,
                }
            }
            _ => None,
        };
        if let Some(cases) = cases {
            places.push((range, cases));
        }
    }
    // What one statement writes, another could read.
    if !places.is_empty() && binds_mutably(block.syntax()) {
        return None;
    }
    let with = |kept: Option<(usize, &str)>| {
        let mut text = String::new();
        let mut from = 0;
        for (at, (range, _)) in places.iter().enumerate() {
            text.push_str(body.get(from..usize::from(range.start()))?);
            text.push_str(match kept {
                Some((place, case)) if place == at => case,
                _ => "();",
            });
            from = usize::from(range.end());
        }
        text.push_str(body.get(from..)?);
        Some(text)
    };
    let rest = with(None)?;
    // A call that is no statement of its own runs the check unread.
    if checks
        .iter()
        .any(|check| super::count_name_tokens(&rest, &check.name) > 0)
    {
        return None;
    }
    bodies.push(rest);
    for (place, (_, cases)) in places.iter().enumerate() {
        for case in cases {
            if bodies.len() >= MAX_CASES {
                return None;
            }
            let text = with(Some((place, case)))?;
            write_out(&text, checks, nesting + 1, bodies)?;
        }
    }
    Some(())
}

/// Whether a local of `node` can change after it is bound.
fn binds_mutably(node: &SyntaxNode) -> bool {
    node.descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|pattern| pattern.mut_token().is_some())
}

/// Whether running `node` may stop before its end.
fn leaves_early(node: &SyntaxNode) -> bool {
    node.descendants().any(|node| {
        ast::ReturnExpr::can_cast(node.kind())
            || ast::TryExpr::can_cast(node.kind())
            || ast::BreakExpr::can_cast(node.kind())
            || ast::ContinueExpr::can_cast(node.kind())
    })
}

/// The statements of `block` as they are spelled.
fn statements_of(block: &ast::BlockExpr) -> Option<String> {
    let text = block.stmt_list()?.syntax().text().to_string();
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    // A line comment at the end would take in what follows it.
    Some(format!("{}\n;", inner.trim_end()))
}

/// `check(12, true)` as the statements of `check`, its parameters bound.
fn called(call: &ast::CallExpr, check: &FunctionSummary) -> Option<String> {
    let parse = parse_clean_source_file_memoized(check.body.as_str())?;
    let item = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let (parameters, block) = (item.param_list()?, item.body()?);
    if parameters.self_param().is_some()
        || item.generic_param_list().is_some()
        || names_a_cfg(check.body.as_str())
        || leaves_early(block.syntax())
        || binds_mutably(item.syntax())
    {
        return None;
    }
    let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
    let parameters: Vec<ast::Pat> = parameters
        .params()
        .map(|parameter| parameter.pat())
        .collect::<Option<_>>()?;
    if arguments.len() != parameters.len() {
        return None;
    }
    let mut text = String::new();
    for (parameter, argument) in parameters.iter().zip(&arguments) {
        // `check(*want)` for a parameter `want`: the name is bound already, and
        // a reference is read as the value behind it.
        let handed_on = pattern_name(parameter)
            .zip(lent_name(argument))
            .is_some_and(|(parameter, argument)| parameter == argument);
        if !handed_on {
            bind(parameter, argument, &mut text)?;
        }
    }
    text.push_str(&statements_of(&block)?);
    Some(text)
}

fn pattern_name(pattern: &ast::Pat) -> Option<String> {
    match pattern {
        ast::Pat::IdentPat(name) if name.pat().is_none() => Some(name.name()?.text().to_string()),
        _ => None,
    }
}

/// The local that `want`, `*want` and `&want` name.
fn lent_name(expr: &ast::Expr) -> Option<String> {
    match expr {
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Deref) => {
            lent_name(&prefix.expr()?)
        }
        ast::Expr::RefExpr(lent) if lent.mut_token().is_none() => lent_name(&lent.expr()?),
        _ => plain_name(expr),
    }
}

/// The rows of `for (x, want) in [(5, 5), (3, 3)] { .. }`, each as the
/// statements of the loop with its names bound.
fn rows(table: &ast::ForExpr, body: &str) -> Option<Vec<String>> {
    let block = table.loop_body()?;
    if table.label().is_some() || leaves_early(block.syntax()) {
        return None;
    }
    let at = usize::from(table.syntax().text_range().start());
    let elements = elements(table.iterable()?, body, at, 0)?;
    let (pattern, statements) = (table.pat()?, statements_of(&block)?);
    if elements.is_empty() || elements.len() > MAX_CASES {
        return None;
    }
    elements
        .iter()
        .map(|element| {
            let mut text = String::new();
            bind(&pattern, element, &mut text)?;
            text.push_str(&statements);
            Some(text)
        })
        .collect()
}

/// The elements of a table that is written out: an array, `vec![..]`, a
/// reference to one, an iterator over one, or a local that holds one.
fn elements(table: ast::Expr, body: &str, at: usize, depth: usize) -> Option<Vec<ast::Expr>> {
    if depth > MAX_NESTING {
        return None;
    }
    let inner = match &table {
        ast::Expr::ArrayExpr(array) => {
            return match array.kind() {
                ast::ArrayExprKind::ElementList(elements) => Some(elements.collect()),
                ast::ArrayExprKind::Repeat { .. } => None,
            };
        }
        ast::Expr::MacroExpr(call) => {
            let call = call.macro_call()?;
            if call.path()?.syntax().text() != "vec" {
                return None;
            }
            parse_operand(&bracketed(&call.token_tree()?.syntax().text().to_string())?)?
        }
        ast::Expr::RefExpr(lent) if lent.mut_token().is_none() => lent.expr()?,
        ast::Expr::ParenExpr(paren) => paren.expr()?,
        ast::Expr::MethodCallExpr(call)
            if matches!(
                call.name_ref()?.text(),
                "iter" | "into_iter" | "copied" | "cloned"
            ) && call.arg_list()?.args().next().is_none() =>
        {
            call.receiver()?
        }
        ast::Expr::PathExpr(_) => {
            let name = plain_name(&table)?;
            if !test_has_one_immutable_let_before(body, &name, at) {
                return None;
            }
            parse_operand(&let_initializer_at(body, &name, Some(at))?)?
        }
        _ => return None,
    };
    elements(inner, body, at, depth + 1)
}

/// Write the `let`s that give the names of `pattern` their parts of `value`.
fn bind(pattern: &ast::Pat, value: &ast::Expr, text: &mut String) -> Option<()> {
    match (pattern, value) {
        (ast::Pat::ParenPat(inner), _) => bind(&inner.pat()?, value, text),
        (_, ast::Expr::ParenExpr(inner)) => bind(pattern, &inner.expr()?, text),
        (ast::Pat::RefPat(inner), ast::Expr::RefExpr(lent)) => {
            bind(&inner.pat()?, &lent.expr()?, text)
        }
        // The elements of `&[..]` are lent without being written so.
        (ast::Pat::RefPat(inner), _) => bind(&inner.pat()?, value, text),
        (ast::Pat::IdentPat(name), _)
            if name.pat().is_none() && name.mut_token().is_none() && name.ref_token().is_none() =>
        {
            text.push_str(&format!(
                "let {} = {};\n",
                name.name()?.text(),
                value.syntax().text()
            ));
            Some(())
        }
        (ast::Pat::TuplePat(names), ast::Expr::TupleExpr(values)) => {
            let names: Vec<ast::Pat> = names.fields().collect();
            let values: Vec<ast::Expr> = values.fields().collect();
            if names.len() != values.len() {
                return None;
            }
            names
                .iter()
                .zip(&values)
                .try_for_each(|(name, value)| bind(name, value, text))
        }
        (ast::Pat::WildcardPat(_), _) => Some(()),
        _ => None,
    }
}
