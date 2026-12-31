//! One form for the ways of writing the same code (#23424).
//!
//! The form is text for comparing, never shown and not Rust: each compound
//! expression stands in `⟨ ⟩`, so parentheses say nothing more, and every
//! match arm, `else` and closure has a block. Tokens a rule does not name are
//! kept as they are.

use super::format_arguments;
use ra_ap_syntax::ast::{HasArgList, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, ast};

/// What becomes of the last expression of a block.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tail {
    /// The function or closure returns it: `x` and `return x;` are one.
    Returned,
    /// It is the value of the block.
    Value,
}

/// The form of the statements in a `STMT_LIST`.
pub(super) fn list(list: &SyntaxNode, tail: Tail) -> String {
    let mut form = Form::default();
    form.list(list, tail);
    form.text
}

/// The form of one statement, or of the last expression, of a list.
pub(super) fn statement(node: &SyntaxNode, tail: Tail) -> String {
    let mut form = Form::default();
    form.statements(std::slice::from_ref(node), tail);
    form.text
}

#[derive(Default)]
struct Form {
    text: String,
}

impl Form {
    fn push(&mut self, word: &str) {
        self.text.push_str(word);
        self.text.push(' ');
    }

    /// `node` written by `write`, alone.
    fn apart(write: impl FnOnce(&mut Self)) -> String {
        let mut form = Self::default();
        write(&mut form);
        form.text
    }

    fn list(&mut self, list: &SyntaxNode, tail: Tail) {
        let mut nodes: Vec<SyntaxNode> = list.children().collect();
        // A `return;` that is the last statement says nothing.
        if tail == Tail::Returned && nodes.last().is_some_and(is_bare_return) {
            nodes.pop();
        }
        self.statements(&nodes, tail);
    }

    /// Whether what it wrote ends by leaving the block (`return`, `break`,
    /// `continue`).
    fn statements(&mut self, nodes: &[SyntaxNode], tail: Tail) -> bool {
        let Some((last, before)) = nodes.split_last() else {
            return false;
        };
        // `let v = E; v` and `E`.
        if let Some((binding, before)) = before.split_last()
            && let Some(value) = returned_binding(binding, last, tail)
        {
            for node in before {
                self.statement(node);
            }
            return self.last(&value, tail);
        }
        for node in before {
            self.statement(node);
        }
        match ast::ExprStmt::cast(last.clone()) {
            // `return x;` at the end of a block, and `return x`.
            Some(statement) => match statement.expr() {
                Some(expr) if leaves(&expr) || is_if(&expr) && no_semicolon(&statement) => {
                    self.last(&expr, tail)
                }
                _ => {
                    self.statement(last);
                    false
                }
            },
            None => match ast::Expr::cast(last.clone()) {
                Some(expr) => self.last(&expr, tail),
                None => {
                    self.statement(last);
                    false
                }
            },
        }
    }

    /// The last expression of a block.
    fn last(&mut self, expr: &ast::Expr, tail: Tail) -> bool {
        let expr = &without_parentheses(expr.clone());
        if expr.attrs().next().is_some() {
            self.node(expr.syntax());
            return false;
        }
        match expr {
            ast::Expr::IfExpr(branch) => {
                let Some((condition, then)) = branch.condition().zip(branch.then_branch()) else {
                    self.node(expr.syntax());
                    return false;
                };
                let Some(otherwise) = branch.else_branch() else {
                    self.if_without_else(&condition, &then);
                    return false;
                };
                self.push("if");
                self.condition(&condition);
                self.push("{");
                let left = self.block(&then, tail);
                self.push("}");
                // `if c { return a; } else { b }` and `if c { return a; } b`.
                if !left {
                    self.push("else {");
                }
                let rest_left = match &otherwise {
                    ast::ElseBranch::Block(block) if plain_block(block) => self.block(block, tail),
                    ast::ElseBranch::Block(block) => {
                        self.node(block.syntax());
                        false
                    }
                    ast::ElseBranch::IfExpr(next) => {
                        self.last(&ast::Expr::IfExpr(next.clone()), tail)
                    }
                };
                if !left {
                    self.push("}");
                }
                left && rest_left
            }
            ast::Expr::MatchExpr(choice) if tail == Tail::Returned => {
                self.match_expr(choice, tail);
                false
            }
            ast::Expr::ReturnExpr(returned) => {
                match returned.expr() {
                    Some(value) if tail == Tail::Returned => return self.last(&value, tail),
                    value => {
                        self.push("return");
                        if let Some(value) = value {
                            self.node(value.syntax());
                        }
                    }
                }
                true
            }
            _ if leaves(expr) => {
                self.node(expr.syntax());
                true
            }
            _ if tail == Tail::Returned => {
                self.push("return");
                self.node(expr.syntax());
                true
            }
            _ => {
                self.node(expr.syntax());
                false
            }
        }
    }

    fn block(&mut self, block: &ast::BlockExpr, tail: Tail) -> bool {
        let Some(list) = block.stmt_list() else {
            return false;
        };
        let nodes: Vec<SyntaxNode> = list.syntax().children().collect();
        self.statements(&nodes, tail)
    }

    /// A match arm, an `else` or a closure body: braces around it or not.
    fn body(&mut self, expr: &ast::Expr, tail: Tail) {
        self.push("{");
        match expr {
            ast::Expr::BlockExpr(block) if plain_block(block) => {
                self.block(block, tail);
            }
            expr => {
                self.last(expr, tail);
            }
        }
        self.push("}");
    }

    fn statement(&mut self, node: &SyntaxNode) {
        match ast::Stmt::cast(node.clone()) {
            Some(ast::Stmt::LetStmt(binding)) if binding.attrs().next().is_none() => {
                self.binding(&binding);
            }
            // `return x` needs no `;`.
            Some(ast::Stmt::ExprStmt(statement)) => match statement.expr() {
                Some(expr) if leaves(&expr) => {
                    self.last(&expr, Tail::Value);
                }
                // Written as at the end of a block, where the same `if` may
                // stand in the other version.
                Some(ast::Expr::IfExpr(branch))
                    if no_semicolon(&statement)
                        && branch.else_branch().is_none()
                        && branch.attrs().next().is_none() =>
                {
                    self.last(&ast::Expr::IfExpr(branch), Tail::Value);
                }
                Some(expr) => {
                    self.node(expr.syntax());
                    if !no_semicolon(&statement) {
                        self.push(";");
                    }
                }
                None => {}
            },
            _ => self.node(node),
        }
    }

    /// `let P = E;`, with the ways to take a value out of its variant or leave
    /// written as `let Some(P) = E else { .. };`, or as `let P = E?;` when it
    /// leaves with `return None`.
    fn binding(&mut self, binding: &ast::LetStmt) {
        let (Some(pattern), Some(value)) = (binding.pat(), binding.initializer()) else {
            self.children(binding.syntax());
            return;
        };
        let value = without_parentheses(value);
        let bound = match binding.let_else() {
            Some(otherwise) => otherwise.block_expr().map(|block| {
                (
                    Self::apart(|form| form.node(pattern.syntax())),
                    value.clone(),
                    Self::apart(|form| {
                        form.block(&block, Tail::Value);
                    }),
                )
            }),
            None => taken_out(&value)
                .filter(|(variant, value, otherwise)| {
                    !may_stay_borrowed(variant, value) || !runs_code(otherwise)
                })
                .map(|(variant, value, otherwise)| {
                    let pattern = Self::apart(|form| form.node(pattern.syntax()));
                    (
                        format!("{variant} ( {pattern}) "),
                        value,
                        Self::apart(|form| match &otherwise {
                            ast::Expr::BlockExpr(block) if plain_block(block) => {
                                form.block(block, Tail::Value);
                            }
                            otherwise => {
                                form.last(otherwise, Tail::Value);
                            }
                        }),
                    )
                }),
        };
        self.push("let");
        match bound {
            Some((pattern, value, otherwise)) => {
                let inner = pattern
                    .strip_prefix("Some ( ")
                    .and_then(|rest| rest.strip_suffix(") "));
                if let Some(inner) = inner
                    && binding.ty().is_none()
                    && otherwise == "return None "
                {
                    self.text.push_str(inner);
                    self.push("= ⟨");
                    self.node(value.syntax());
                    self.push("? ⟩ ;");
                    return;
                }
                self.text.push_str(&pattern);
                self.annotation(binding);
                self.push("=");
                self.node(value.syntax());
                self.push("else {");
                // It leaves, so a `;` after its last call says nothing.
                self.text
                    .push_str(otherwise.strip_suffix("; ").unwrap_or(&otherwise));
                self.push("} ;");
            }
            None => {
                self.node(pattern.syntax());
                self.annotation(binding);
                self.push("=");
                self.node(value.syntax());
                self.push(";");
            }
        }
    }

    fn annotation(&mut self, binding: &ast::LetStmt) {
        if let Some(annotation) = binding.ty() {
            self.push(":");
            self.node(annotation.syntax());
        }
    }

    fn node(&mut self, node: &SyntaxNode) {
        let expr = ast::Expr::cast(node.clone());
        if let Some(ast::Expr::ParenExpr(inner)) = &expr
            && inner.attrs().next().is_none()
            && let Some(inner) = inner.expr()
        {
            return self.node(inner.syntax());
        }
        if let Some(ast::Expr::ClosureExpr(closure)) = &expr
            && closure.attrs().next().is_none()
            && let Some(function) = passes_on(closure)
        {
            return self.node(function.syntax());
        }
        let compound = expr.is_some()
            && !matches!(
                node.kind(),
                SyntaxKind::PATH_EXPR | SyntaxKind::LITERAL | SyntaxKind::BLOCK_EXPR
            );
        if compound {
            self.push("⟨");
        }
        self.inside(node, expr);
        if compound {
            self.push("⟩");
        }
    }

    fn inside(&mut self, node: &SyntaxNode, expr: Option<ast::Expr>) {
        if expr
            .as_ref()
            .is_some_and(|expr| expr.attrs().next().is_some())
        {
            return self.children(node);
        }
        match expr {
            Some(ast::Expr::IfExpr(branch)) => {
                if let Some((condition, then)) = branch.condition().zip(branch.then_branch()) {
                    let Some(otherwise) = branch.else_branch() else {
                        return self.if_without_else(&condition, &then);
                    };
                    self.push("if");
                    self.condition(&condition);
                    self.push("{");
                    self.block(&then, Tail::Value);
                    self.push("} else");
                    return match otherwise {
                        ast::ElseBranch::Block(block) => {
                            self.body(&ast::Expr::BlockExpr(block), Tail::Value);
                        }
                        ast::ElseBranch::IfExpr(next) => {
                            self.body(&ast::Expr::IfExpr(next), Tail::Value);
                        }
                    };
                }
            }
            Some(ast::Expr::MatchExpr(choice)) => return self.match_expr(&choice, Tail::Value),
            Some(ast::Expr::ClosureExpr(closure)) => {
                if let Some(body) = closure.body() {
                    for child in node.children_with_tokens() {
                        if child.as_node() == Some(body.syntax()) {
                            break;
                        }
                        self.element(child);
                    }
                    return self.body(&body, Tail::Returned);
                }
            }
            Some(ast::Expr::BinExpr(binary)) => {
                if let Some(ast::BinaryOp::LogicOp(operator)) = binary.op_kind() {
                    return self.chain(&ast::Expr::BinExpr(binary), operator);
                }
            }
            Some(ast::Expr::MacroExpr(call)) => {
                if let Some(call) = call.macro_call()
                    && let Some(form) = format_arguments::form(&call)
                {
                    return self.push(&form);
                }
            }
            _ => {}
        }
        if node.kind() == SyntaxKind::STMT_LIST {
            self.push("{");
            self.list(node, Tail::Value);
            return self.push("}");
        }
        // `P { a: a }` and `P { a }`, in an expression and in a pattern.
        if let Some(value) = shorthand(node) {
            return self.push(&value);
        }
        self.children(node);
    }

    fn children(&mut self, node: &SyntaxNode) {
        for child in node.children_with_tokens() {
            self.element(child);
        }
    }

    fn element(&mut self, element: NodeOrToken<SyntaxNode, SyntaxToken>) {
        match element {
            NodeOrToken::Node(node) => self.node(&node),
            NodeOrToken::Token(token) => {
                if let Some(text) = token_text(&token) {
                    self.push(&text);
                }
            }
        }
    }

    fn condition(&mut self, condition: &ast::Expr) {
        self.node(condition.syntax());
    }

    /// `if a { if b { .. } }` and `if a && b { .. }`, when neither binds.
    fn if_without_else(&mut self, condition: &ast::Expr, then: &ast::BlockExpr) {
        self.push("if");
        let mut conditions = vec![condition.clone()];
        let mut body = then.clone();
        while let Some((condition, inner)) = only_if(&body) {
            conditions.push(condition);
            body = inner;
        }
        if conditions.len() == 1 || conditions.iter().any(binds) {
            self.condition(condition);
            body = then.clone();
        } else {
            self.push("⟨");
            for (at, condition) in conditions.iter().enumerate() {
                if at > 0 {
                    self.push("&&");
                }
                self.chain(condition, ast::LogicOp::And);
            }
            self.push("⟩");
        }
        self.push("{");
        self.block(&body, Tail::Value);
        self.push("}");
    }

    /// The operands of `a && b && c`, however they are grouped.
    fn chain(&mut self, expr: &ast::Expr, operator: ast::LogicOp) {
        let expr = without_parentheses(expr.clone());
        if let ast::Expr::BinExpr(binary) = &expr
            && binary.op_kind() == Some(ast::BinaryOp::LogicOp(operator))
            && binary.attrs().next().is_none()
            && let (Some(left), Some(right)) = (binary.lhs(), binary.rhs())
        {
            self.chain(&left, operator);
            self.push(match operator {
                ast::LogicOp::And => "&&",
                ast::LogicOp::Or => "||",
            });
            return self.chain(&right, operator);
        }
        self.node(expr.syntax());
    }

    fn match_expr(&mut self, choice: &ast::MatchExpr, tail: Tail) {
        let (Some(value), Some(arms)) = (choice.expr(), choice.match_arm_list()) else {
            return self.children(choice.syntax());
        };
        self.push("match");
        self.node(value.syntax());
        self.push("{");
        for child in arms.syntax().children() {
            let arm = ast::MatchArm::cast(child.clone());
            let body = arm.as_ref().and_then(ast::MatchArm::expr);
            let Some((arm, body)) = arm.zip(body) else {
                self.node(&child);
                continue;
            };
            for part in arm.syntax().children_with_tokens() {
                if part.as_node() == Some(body.syntax()) {
                    break;
                }
                self.element(part);
            }
            self.body(&body, tail);
        }
        self.push("}");
    }
}

/// The text of a token that counts, in one spelling.
pub(super) fn token_text(token: &SyntaxToken) -> Option<String> {
    let text = token.text();
    match token.kind() {
        kind if kind.is_trivia() => None,
        SyntaxKind::COMMA
            if super::super::rewrapped_statement::is_optional_trailing_comma(token) =>
        {
            None
        }
        // `100_000` and `100000`.
        SyntaxKind::INT_NUMBER | SyntaxKind::FLOAT_NUMBER => Some(text.replace('_', "")),
        // A `mut` nobody needs: both versions compile, so without it nothing
        // writes to the name.
        SyntaxKind::MUT_KW if is_binding_of_a_statement(token) => None,
        // `core` holds a part of `std` under the same names.
        SyntaxKind::IDENT if text == "core" && starts_a_path(token) => Some("std".to_string()),
        _ => Some(text.to_string()),
    }
}

/// `mut` of `let mut v` or of a parameter, not of a name inside a pattern,
/// where it can also say to copy.
fn is_binding_of_a_statement(token: &SyntaxToken) -> bool {
    token
        .parent()
        .filter(|node| node.kind() == SyntaxKind::IDENT_PAT)
        .and_then(|node| node.parent())
        .is_some_and(|node| matches!(node.kind(), SyntaxKind::LET_STMT | SyntaxKind::PARAM))
}

/// Whether `token` is the first of several segments of a path.
fn starts_a_path(token: &SyntaxToken) -> bool {
    let path = token
        .parent_ancestors()
        .find_map(ast::Path::cast)
        .filter(|path| path.qualifier().is_none());
    path.is_some_and(|path| {
        path.syntax()
            .parent()
            .is_some_and(|parent| parent.kind() == SyntaxKind::PATH)
    })
}

fn without_parentheses(mut expr: ast::Expr) -> ast::Expr {
    while let ast::Expr::ParenExpr(outer) = &expr
        && outer.attrs().next().is_none()
        && let Some(inner) = outer.expr()
    {
        expr = inner;
    }
    expr
}

/// Whether `expr` leaves the block it stands in.
fn leaves(expr: &ast::Expr) -> bool {
    matches!(
        expr,
        ast::Expr::ReturnExpr(_) | ast::Expr::BreakExpr(_) | ast::Expr::ContinueExpr(_)
    ) && expr.attrs().next().is_none()
}

fn is_bare_return(node: &SyntaxNode) -> bool {
    let expr = match ast::ExprStmt::cast(node.clone()) {
        Some(statement) => statement.expr(),
        None => ast::Expr::cast(node.clone()),
    };
    matches!(expr, Some(ast::Expr::ReturnExpr(returned))
        if returned.expr().is_none() && returned.attrs().next().is_none())
}

fn is_if(expr: &ast::Expr) -> bool {
    matches!(expr, ast::Expr::IfExpr(_))
}

fn no_semicolon(statement: &ast::ExprStmt) -> bool {
    statement.semicolon_token().is_none()
}

/// `{ .. }` and no `unsafe`, `async`, `const`, label or attribute.
fn plain_block(block: &ast::BlockExpr) -> bool {
    block.modifier().is_none()
        && block.attrs().next().is_none()
        && block.stmt_list().is_some_and(|list| {
            list.syntax()
                .children()
                .all(|node| node.kind() != SyntaxKind::ATTR)
        })
}

/// `E` in `let v = E; v`, and in `let v = E; return v;` where the function
/// ends.
fn returned_binding(binding: &SyntaxNode, last: &SyntaxNode, tail: Tail) -> Option<ast::Expr> {
    let binding = ast::LetStmt::cast(binding.clone())?;
    if binding.ty().is_some() || binding.let_else().is_some() || binding.attrs().next().is_some() {
        return None;
    }
    let name = plain_name(&binding.pat()?)?;
    let value = binding.initializer()?;
    let mut last = match ast::ExprStmt::cast(last.clone()) {
        Some(statement) => statement.expr().filter(leaves)?,
        None => ast::Expr::cast(last.clone())?,
    };
    if tail == Tail::Returned
        && leaves(&last)
        && let ast::Expr::ReturnExpr(returned) = &last
    {
        last = returned.expr()?;
    }
    (names(&without_parentheses(last), &name) && taken_out(&value).is_none()).then_some(value)
}

/// The name a pattern binds and nothing else: no `ref`, no `@`.
fn plain_name(pattern: &ast::Pat) -> Option<String> {
    let ast::Pat::IdentPat(pattern) = pattern else {
        return None;
    };
    (pattern.ref_token().is_none() && pattern.at_token().is_none())
        .then(|| pattern.name().map(|name| name.text().to_string()))?
}

/// Whether `expr` is the bare name.
fn names(expr: &ast::Expr, name: &str) -> bool {
    matches!(expr, ast::Expr::PathExpr(path)
        if path.attrs().next().is_none()
            && path
                .path()
                .and_then(|path| path.as_single_name_ref())
                .is_some_and(|single| single.text() == name))
}

/// `(Some, E, D)` for `match E { Some(v) => v, None => D }` and `if let Some(v)
/// = E { v } else { D }`.
fn taken_out(value: &ast::Expr) -> Option<(String, ast::Expr, ast::Expr)> {
    let value = without_parentheses(value.clone());
    if value.attrs().next().is_some() {
        return None;
    }
    match value {
        ast::Expr::MatchExpr(choice) => {
            let arms = choice.match_arm_list()?;
            let nodes: Vec<SyntaxNode> = arms.syntax().children().collect();
            let [first, second] = nodes.as_slice() else {
                return None;
            };
            let (first, second) = (
                ast::MatchArm::cast(first.clone())?,
                ast::MatchArm::cast(second.clone())?,
            );
            if [&first, &second]
                .iter()
                .any(|arm| arm.guard().is_some() || arm.attrs().next().is_some())
            {
                return None;
            }
            let taken = |arm: &ast::MatchArm| variant_value(&arm.pat()?, &arm.expr()?);
            let (variant, otherwise) = match (taken(&first), taken(&second)) {
                (Some(variant), None) if !binds_a_name(&second.pat()?) => (variant, second),
                // A `_` arm that stands first takes every value.
                (None, Some(variant))
                    if !binds_a_name(&first.pat()?)
                        && !matches!(first.pat()?, ast::Pat::WildcardPat(_)) =>
                {
                    (variant, first)
                }
                _ => return None,
            };
            Some((
                variant,
                without_parentheses(choice.expr()?),
                otherwise.expr()?,
            ))
        }
        ast::Expr::IfExpr(branch) => {
            let ast::Expr::LetExpr(condition) = branch.condition()? else {
                return None;
            };
            let then = ast::Expr::BlockExpr(branch.then_branch()?);
            let variant = variant_value(&condition.pat()?, &then)?;
            let otherwise = match branch.else_branch()? {
                ast::ElseBranch::Block(block) => ast::Expr::BlockExpr(block),
                ast::ElseBranch::IfExpr(next) => ast::Expr::IfExpr(next),
            };
            Some((variant, without_parentheses(condition.expr()?), otherwise))
        }
        _ => None,
    }
}

/// `Some` when `pattern` is `Some(v)` and `body` is `v` or `{ v }`.
fn variant_value(pattern: &ast::Pat, body: &ast::Expr) -> Option<String> {
    let ast::Pat::TupleStructPat(pattern) = pattern else {
        return None;
    };
    let mut fields = pattern.fields();
    let (field, None) = (fields.next()?, fields.next()) else {
        return None;
    };
    let ast::Pat::IdentPat(bound) = &field else {
        return None;
    };
    if bound.mut_token().is_some() {
        return None;
    }
    let name = plain_name(&field)?;
    let body = match body {
        ast::Expr::BlockExpr(block) if plain_block(block) => {
            let list = block.stmt_list()?;
            let mut nodes = list.syntax().children();
            let (node, None) = (nodes.next()?, nodes.next()) else {
                return None;
            };
            ast::Expr::cast(node)?
        }
        body => body.clone(),
    };
    names(&without_parentheses(body), &name).then(|| {
        Form::apart(|form| {
            if let Some(path) = pattern.path() {
                form.node(path.syntax());
            }
        })
        .trim_end()
        .to_string()
    })
}

/// Whether something `value` borrowed may live while the other arm runs. In a
/// `match` and an `if let` it does, in a `let .. else` it does not: `match
/// c.borrow_mut().pop()` panics when that arm borrows `c` again. One call that
/// gave `None` left nothing behind; an `Err` can hold a guard (`m.lock()`).
fn may_stay_borrowed(variant: &str, value: &ast::Expr) -> bool {
    let makes_a_value = |kind| {
        matches!(
            kind,
            SyntaxKind::CALL_EXPR
                | SyntaxKind::METHOD_CALL_EXPR
                | SyntaxKind::MACRO_CALL
                | SyntaxKind::AWAIT_EXPR
                | SyntaxKind::RECORD_EXPR
        )
    };
    let made = (value.syntax().descendants())
        .filter(|node| makes_a_value(node.kind()))
        .count();
    made > 1 || made == 1 && !(variant == "Some" && makes_a_value(value.syntax().kind()))
}

/// Whether `expr` calls anything but a variant (`Err(Missing)`).
fn runs_code(expr: &ast::Expr) -> bool {
    expr.syntax().descendants().any(|node| match node.kind() {
        SyntaxKind::CALL_EXPR => !ast::CallExpr::cast(node)
            .and_then(|call| match call.expr()? {
                ast::Expr::PathExpr(path) => path.path()?.segment()?.name_ref(),
                _ => None,
            })
            .is_some_and(|name| name.text().starts_with(|first: char| first.is_uppercase())),
        SyntaxKind::METHOD_CALL_EXPR | SyntaxKind::MACRO_CALL | SyntaxKind::AWAIT_EXPR => true,
        _ => false,
    })
}

/// Whether `pattern` binds a name, or may: `None` and `Error::Empty` do not.
fn binds_a_name(pattern: &ast::Pat) -> bool {
    pattern
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|bound| {
            bound
                .name()
                .is_none_or(|name| !name.text().starts_with(|first: char| first.is_uppercase()))
        })
}

/// The condition and the block of the `if` that is all of `block`.
fn only_if(block: &ast::BlockExpr) -> Option<(ast::Expr, ast::BlockExpr)> {
    if !plain_block(block) {
        return None;
    }
    let list = block.stmt_list()?;
    let mut nodes = list.syntax().children();
    let (node, None) = (nodes.next()?, nodes.next()) else {
        return None;
    };
    let expr = match ast::ExprStmt::cast(node.clone()) {
        Some(statement) => statement.expr()?,
        None => ast::Expr::cast(node)?,
    };
    let ast::Expr::IfExpr(inner) = expr else {
        return None;
    };
    (inner.else_branch().is_none() && inner.attrs().next().is_none())
        .then(|| inner.condition().zip(inner.then_branch()))?
}

/// Whether `condition` holds a `let`.
fn binds(condition: &ast::Expr) -> bool {
    condition
        .syntax()
        .descendants()
        .any(|node| node.kind() == SyntaxKind::LET_EXPR)
}

/// `f` for `|a, b| f(a, b)`.
fn passes_on(closure: &ast::ClosureExpr) -> Option<ast::Expr> {
    if closure.ret_type().is_some()
        || closure.async_token().is_some()
        || closure.move_token().is_some()
    {
        return None;
    }
    let ast::Expr::CallExpr(call) = without_parentheses(closure.body()?) else {
        return None;
    };
    let function = call.expr()?;
    if !matches!(function, ast::Expr::PathExpr(_)) || call.attrs().next().is_some() {
        return None;
    }
    let parameters = closure
        .param_list()?
        .params()
        .map(|parameter| {
            parameter
                .ty()
                .is_none()
                .then(|| plain_name(&parameter.pat()?))?
        })
        .collect::<Option<Vec<_>>>()?;
    let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
    (!parameters.is_empty()
        && parameters.len() == arguments.len()
        && parameters
            .iter()
            .zip(&arguments)
            .all(|(name, argument)| names(argument, name))
        && !parameters.iter().any(|name| names(&function, name)))
    .then_some(function)
}

/// `a` for the field `a: a` of a struct expression or pattern.
fn shorthand(node: &SyntaxNode) -> Option<String> {
    if let Some(field) = ast::RecordExprField::cast(node.clone()) {
        let name = field.name_ref()?.text().to_string();
        return (field.colon_token().is_some()
            && field.attrs().next().is_none()
            && names(&field.expr()?, &name))
        .then_some(name);
    }
    let field = ast::RecordPatField::cast(node.clone())?;
    let name = field.name_ref()?.text().to_string();
    (field.colon_token().is_some()
        && field.attrs().next().is_none()
        && !field
            .syntax()
            .descendants()
            .any(|node| ast::IdentPat::cast(node).is_some_and(|bound| bound.mut_token().is_some()))
        && plain_name(&field.pat()?)? == name)
        .then_some(name)
}
