//! #20229: the both-versions fold of an owner that calls itself.
//!
//! `if n <= 1 { return 1; } n * cut(n - 1)` changed to `n + cut(n - 1)`
//! returns 1 on both versions at 0 and 1, so `assert_eq!(cut(1), 1);` passes
//! on both. The fold stopped at the call `cut(n - 1)`: it could not find an
//! input at which the versions differ, took the change for a rewrite, and
//! the assertion kept its credit.
//!
//! [`fold_form`] says when the call can be read as the version's own text
//! run again, and [`SelfCalls`] bounds how often it is. Each version calls
//! itself, never the other. Only the invisibility reading
//! ([`super::change_is_invisible_at_receiver`]) sets a [`SelfCalls`]; it can
//! withhold credit and never grants it, and a fold that runs out of calls
//! has no value, which withholds nothing.
//!
//! The old version is the owner with one changed line put back. When the diff
//! changes another line of the owner too, that text is neither version: a
//! test can pass at it and at the new one and still fail on the real old one.
//! So the reading needs the change to be the owner's only one
//! ([`FoldHelpers::reads_self_calls`]).

use super::helper_call::{block_tokens, every_occurrence_is_bare_call, plain_header};
use super::{FoldHelpers, FoldPlan, Token, Value, declared_integer_range};
use crate::analysis::facts::{FunctionContainer, FunctionImplContext, FunctionSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::analysis::syntax::run_memo::{self, Product};
use ra_ap_syntax::{AstNode, ast, ast::HasName};
use std::cell::Cell;
use std::rc::Rc;

/// How many calls of itself one owner call may make in all, so that a body
/// with two self calls does not grow without bound.
const MAX_CALLS: usize = 64;
/// How deep the calls may nest. The fold is itself recursive, so this and the
/// size limits below together bound the stack one owner call takes: about
/// 1 MiB in a debug build, within the 2 MiB a spawned thread gets.
const MAX_DEPTH: usize = 12;
/// The largest body read, in tokens.
const MAX_TOKENS: usize = 160;
/// How deep the body's parentheses and braces may nest.
const MAX_NESTING: usize = 8;
/// How many `if`s the body may hold; each leading exit nests the rest.
const MAX_BRANCHES: usize = 8;

/// One owner version that calls itself, with the calls made so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SelfCalls {
    name: String,
    body: String,
    calls: Cell<usize>,
    depth: Cell<usize>,
}

impl SelfCalls {
    /// The version `body` of the owner `name`, in the form [`fold_form`]
    /// returned.
    pub(super) fn new(name: &str, body: &str) -> Self {
        Self {
            name: name.to_string(),
            body: body.to_string(),
            calls: Cell::new(0),
            depth: Cell::new(0),
        }
    }

    pub(super) fn is_named(&self, name: &str) -> bool {
        self.name == name
    }

    /// Starts a new owner call.
    pub(super) fn restart(&self) {
        self.calls.set(0);
        self.depth.set(0);
    }

    /// This version's value at `arguments`, with `helpers` (which hold this
    /// value) read inside it as well.
    pub(super) fn fold(&self, arguments: &[i128], helpers: &FoldHelpers) -> Option<Value> {
        if self.calls.get() >= MAX_CALLS || self.depth.get() >= MAX_DEPTH {
            return None;
        }
        self.calls.set(self.calls.get() + 1);
        self.depth.set(self.depth.get() + 1);
        let plan = run_memo::memoize(Product::OwnerFoldPlan, 0, &self.body, || {
            Rc::new(FoldPlan::read(&self.body))
        });
        let value = plan
            .as_ref()
            .as_ref()
            .and_then(|plan| plan.fold(arguments, None, Some(helpers)));
        self.depth.set(self.depth.get() - 1);
        value
    }
}

/// `body`, one version of `owner`, in the form the fold reads when it calls
/// itself; `None` when it does not, or when the call may mean anything else.
///
/// The owner is a free function with a plain header (no generics, `async`,
/// `unsafe` or `extern`) whose parameters and result all have one declared
/// integer type, so that a call's argument is held to the width it is
/// computed in. Its block is small ([`is_small`]), and every use of its name
/// there is a bare call. An attribute does not tokenize, so a block that
/// holds one is refused. Each leading `if C { return E; }` becomes the
/// `if C { E } else { .. }` it stands for, since the fold reads no `return`.
pub(super) fn fold_form(owner: &FunctionSummary, body: &str) -> Option<String> {
    if owner.item.container != FunctionContainer::Free
        || owner.impl_context != FunctionImplContext::Free
        || owner.item.has_self_param
        || !plain_header(body, &owner.name)
    {
        return None;
    }
    let tokens = block_tokens(body)?;
    let names_itself = tokens
        .iter()
        .any(|token| matches!(token, Token::Ident(name) if *name == owner.name));
    if !names_itself || !is_small(&tokens) || !every_occurrence_is_bare_call(&tokens, &owner.name) {
        return None;
    }
    let parse = parse_clean_source_file_memoized(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.name()?.text() != owner.name.as_str() {
        return None;
    }
    let returned = function.ret_type()?.ty()?.syntax().text().to_string();
    declared_integer_range(&returned)?;
    let one_type = function.param_list()?.params().all(|param| {
        param
            .ty()
            .is_some_and(|ty| ty.syntax().text() == returned.as_str())
    });
    let block = function.body()?;
    if !one_type {
        return None;
    }
    let range = block.syntax().text_range();
    let offset = usize::from(function.syntax().text_range().start());
    let before = body.get(offset..usize::from(range.start()))?;
    Some(format!("{before}{}", returns_as_branches(&block)?))
}

/// Whether the body `tokens` stay within the limits that keep the recursive
/// fold's stack and time bounded. Two prefix operators in a row (`!!`) nest
/// like parentheses do, and no body needs them.
fn is_small(tokens: &[Token]) -> bool {
    let mut open = 0usize;
    let mut deepest = 0usize;
    for token in tokens {
        match token {
            Token::Symbol("(" | "{") => {
                open += 1;
                deepest = deepest.max(open);
            }
            Token::Symbol(")" | "}") => open = open.saturating_sub(1),
            _ => {}
        }
    }
    let branches = tokens
        .iter()
        .filter(|token| matches!(token, Token::Ident(word) if word == "if"))
        .count();
    let stacked_prefix = tokens
        .windows(2)
        .any(|pair| matches!(pair, [Token::Symbol("!" | "-"), Token::Symbol("!" | "-")]));
    tokens.len() <= MAX_TOKENS
        && deepest <= MAX_NESTING
        && branches <= MAX_BRANCHES
        && !stacked_prefix
}

/// `block` with its early returns written as branches; its own text when it
/// has no statement.
fn returns_as_branches(block: &ast::BlockExpr) -> Option<String> {
    let mut statements: Vec<ast::Stmt> = block.statements().collect();
    if statements.is_empty() {
        return Some(block.syntax().text().to_string());
    }
    let tail = match block.tail_expr() {
        Some(tail) => tail,
        None => returned_by(&statements.pop()?)?,
    };
    let mut value = format!("{{\n{}\n}}", tail.syntax().text());
    if statements.is_empty() {
        return Some(value);
    }
    for statement in statements.iter().rev() {
        let ast::Stmt::ExprStmt(statement) = statement else {
            return None;
        };
        let ast::Expr::IfExpr(exit) = statement.expr()? else {
            return None;
        };
        if exit.else_branch().is_some() {
            return None;
        }
        let taken = exit.then_branch()?;
        let mut inside = taken.statements();
        let returned = match (inside.next(), inside.next(), taken.tail_expr()) {
            (Some(only), None, None) => returned_by(&only)?,
            (None, None, Some(ast::Expr::ReturnExpr(only))) => only.expr()?,
            _ => return None,
        };
        value = format!(
            "if {} {{\n{}\n}} else {value}",
            exit.condition()?.syntax().text(),
            returned.syntax().text(),
        );
    }
    Some(format!("{{\n{value}\n}}"))
}

/// `E` of the statement `return E;`.
fn returned_by(statement: &ast::Stmt) -> Option<ast::Expr> {
    match statement {
        ast::Stmt::ExprStmt(statement) => match statement.expr()? {
            ast::Expr::ReturnExpr(exit) => exit.expr(),
            _ => None,
        },
        _ => None,
    }
}
