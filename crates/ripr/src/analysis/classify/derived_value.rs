//! Whether an asserted value may come from an earlier call through locals
//! (#7894): `let c = build(3); let d = wrap(c); assert_eq!(d.cap, 4);`.
//!
//! The reading errs towards "may": a name is never cleared once it may hold
//! the value, and every binding form counts. It is asked before an oracle is
//! dropped, so a missed clearing keeps credit and never invents it.

use std::collections::BTreeSet;

use ra_ap_syntax::{
    AstNode, Edition, SourceFile, SyntaxKind, SyntaxNode, SyntaxToken,
    ast::{self, HasArgList},
};

/// The locals of `test_body` that may hold a value derived from a call of a
/// name `is_source` accepts. It depends on no assertion, so a caller computes
/// it once per test and asks [`asserted_value_may_derive`] for each assertion.
pub(super) fn carrying_locals(
    test_body: &str,
    is_source: &dyn Fn(&str) -> bool,
) -> BTreeSet<String> {
    let body = SourceFile::parse(test_body, Edition::CURRENT).tree();
    let flows: Vec<Flow> = body.syntax().descendants().flat_map(flows_at).collect();
    let mut carrying: BTreeSet<String> = BTreeSet::new();
    loop {
        let before = carrying.len();
        for flow in &flows {
            if flow
                .sources
                .iter()
                .any(|source| carries(source, &carrying, is_source))
            {
                carrying.extend(flow.names.iter().cloned());
            }
        }
        if carrying.len() == before {
            return carrying;
        }
    }
}

/// Whether the operands of `assertion` read one of the `carrying` locals of
/// its test ([`carrying_locals`]) or call a name `is_source` accepts.
pub(super) fn asserted_value_may_derive(
    carrying: &BTreeSet<String>,
    assertion: &str,
    is_source: &dyn Fn(&str) -> bool,
) -> bool {
    let operands = crate::analysis::extract::assertion_oracle_text(assertion);
    let operands = operands.as_deref().unwrap_or(assertion);
    let read = format!("fn read() {{ {operands}; }}");
    let read = SourceFile::parse(&read, Edition::CURRENT).tree();
    // The block alone: the name of the function around it is no call (#21739).
    read.syntax()
        .descendants()
        .find_map(ast::BlockExpr::cast)
        .is_some_and(|block| carries(block.syntax(), carrying, is_source))
}

/// Names that take the value of any of the source nodes.
struct Flow {
    names: BTreeSet<String>,
    sources: Vec<SyntaxNode>,
}

fn flows_at(node: SyntaxNode) -> Vec<Flow> {
    let flow = |names: BTreeSet<String>, sources: Vec<SyntaxNode>| {
        if names.is_empty() || sources.is_empty() {
            Vec::new()
        } else {
            vec![Flow { names, sources }]
        }
    };
    let syntax = |expr: Option<ast::Expr>| -> Vec<SyntaxNode> {
        expr.map(|expr| expr.syntax().clone()).into_iter().collect()
    };
    if let Some(binding) = ast::LetStmt::cast(node.clone()) {
        return flow(bound_names(binding.pat()), syntax(binding.initializer()));
    }
    if let Some(binding) = ast::LetExpr::cast(node.clone()) {
        return flow(bound_names(binding.pat()), syntax(binding.expr()));
    }
    if let Some(looped) = ast::ForExpr::cast(node.clone()) {
        return flow(bound_names(looped.pat()), syntax(looped.iterable()));
    }
    if let Some(matched) = ast::MatchExpr::cast(node.clone()) {
        let names = matched
            .match_arm_list()
            .into_iter()
            .flat_map(|arms| arms.arms())
            .flat_map(|arm| bound_names(arm.pat()))
            .collect();
        return flow(names, syntax(matched.expr()));
    }
    if let Some(assigned) = ast::BinExpr::cast(node.clone()) {
        return match assigned.op_kind() {
            Some(ast::BinaryOp::Assignment { .. }) => {
                flow(read_names(assigned.lhs()), syntax(assigned.rhs()))
            }
            _ => Vec::new(),
        };
    }
    // A closure's parameters may hold whatever the call it is handed to
    // works on, and a call may store any argument in its receiver or in a
    // place it is lent.
    let (receiver, arguments) = if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
        (call.receiver(), call.arg_list())
    } else if let Some(call) = ast::CallExpr::cast(node) {
        (None, call.arg_list())
    } else {
        return Vec::new();
    };
    let arguments: Vec<ast::Expr> = arguments
        .into_iter()
        .flat_map(|arguments| arguments.args())
        .collect();
    let mut names = read_names(receiver.clone());
    for argument in &arguments {
        match argument {
            ast::Expr::RefExpr(lent) if lent.mut_token().is_some() => {
                names.extend(read_names(lent.expr()));
            }
            ast::Expr::ClosureExpr(closure) => {
                for parameter in closure
                    .param_list()
                    .into_iter()
                    .flat_map(|list| list.params())
                {
                    names.extend(bound_names(parameter.pat()));
                }
            }
            _ => {}
        }
    }
    let sources = receiver
        .into_iter()
        .chain(arguments)
        .map(|expr| expr.syntax().clone())
        .collect();
    flow(names, sources)
}

/// The names a pattern binds.
fn bound_names(pattern: Option<ast::Pat>) -> BTreeSet<String> {
    pattern
        .into_iter()
        .flat_map(|pattern| pattern.syntax().descendants())
        .filter_map(ast::Name::cast)
        .map(|name| name.text().to_string())
        .collect()
}

/// The names an expression reads or writes through, fields left out.
fn read_names(expr: Option<ast::Expr>) -> BTreeSet<String> {
    expr.into_iter()
        .flat_map(|expr| identifiers(expr.syntax()))
        .filter(|name| !follows_dot(name))
        .map(|name| name.text().to_string())
        .collect()
}

fn carries(
    node: &SyntaxNode,
    carrying: &BTreeSet<String>,
    is_source: &dyn Fn(&str) -> bool,
) -> bool {
    identifiers(node).any(|name| {
        let text = name.text();
        (!follows_dot(&name) && carrying.contains(text)) || (is_called(&name) && is_source(text))
    })
}

/// Identifier tokens of `node`, those inside a macro's arguments
/// (`vec![build(3)]`) included.
fn identifiers(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT)
}

fn follows_dot(name: &SyntaxToken) -> bool {
    neighbour(name, SyntaxToken::prev_token).is_some_and(|token| token.kind() == SyntaxKind::DOT)
}

/// `name(..)` or `name::<T>(..)`.
fn is_called(name: &SyntaxToken) -> bool {
    neighbour(name, SyntaxToken::next_token)
        .is_some_and(|token| matches!(token.kind(), SyntaxKind::L_PAREN | SyntaxKind::COLON2))
}

fn neighbour(
    name: &SyntaxToken,
    step: fn(&SyntaxToken) -> Option<SyntaxToken>,
) -> Option<SyntaxToken> {
    let mut found = step(name)?;
    while found.kind().is_trivia() {
        found = step(&found)?;
    }
    Some(found)
}

#[cfg(test)]
mod tests;
