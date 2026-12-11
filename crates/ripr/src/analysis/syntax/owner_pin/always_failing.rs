//! A top-level test statement that fails whatever the owner returns (#19186).
//!
//! A pin that sits beside such a statement cannot be the reason the test
//! fails or passes: the test fails on the old source and on the changed one,
//! so crediting the pin as a discriminator would read `exposed` for a test
//! that cannot notice a wrong value. The reading is purely lexical and
//! deliberately narrow. Only the test body's own top-level statements and
//! `let` initializers are read, never an `if`, a loop, a closure or a nested
//! block, and only these closed literal forms count:
//!
//! - a statement-position `panic!`, `todo!`, `unimplemented!` or
//!   `unreachable!` (a `let` initializer macro is the unfinished-stub shape);
//! - `assert_eq!(a, b)` over two unequal plain literals, `assert_ne!(a, b)`
//!   over two equal ones, and `assert!(false)` or `assert!(!true)`;
//! - `None.unwrap()` and `None.expect(..)`;
//! - indexing an empty `vec![]` or `[]` literal by an integer literal,
//!   directly or through an immutable top-level `let` of that literal that no
//!   later top-level `let` rebinds.
//!
//! The scan stops at the first top-level statement that can leave the test
//! early (`return`, `?`, `let ... else`, `break`/`continue`, a `return` or `?`
//! token inside a macro): a later statement may never run. A statement under
//! `#[cfg]`/`#[cfg_attr]` is not counted as failing. `None.unwrap()` is not
//! read when the file declares or imports its own `None`.
//!
//! `debug_assert*` is not read (a release test build drops it). A rebound
//! macro name is refused by the shared binding authority at admission.
use super::operand_tokens;
use ra_ap_syntax::{
    AstNode, SyntaxKind,
    ast::{self, HasArgList, HasName},
};
use std::collections::BTreeSet;

/// The text of the first top-level statement of `body` that always fails.
pub(super) fn always_failing_statement(body: &ast::BlockExpr) -> Option<String> {
    let list = body.stmt_list()?;
    let mut empties: BTreeSet<String> = BTreeSet::new();
    let none_is_option = !file_shadows_none(body.syntax());
    for statement in list.statements() {
        let cfg_gated = has_cfg_attribute(statement.syntax());
        let expression = match &statement {
            ast::Stmt::ExprStmt(stmt) => stmt.expr(),
            ast::Stmt::LetStmt(stmt) => {
                for name in stmt
                    .pat()
                    .into_iter()
                    .flat_map(|pat| pat.syntax().descendants().filter_map(ast::IdentPat::cast))
                    .filter_map(|ident| ident.name())
                {
                    empties.remove(name.text());
                }
                if stmt.let_else().is_some() {
                    return None;
                }
                if let (Some(ast::Pat::IdentPat(ident)), Some(init)) =
                    (stmt.pat(), stmt.initializer())
                    && ident.mut_token().is_none()
                    && ident.ref_token().is_none()
                    && ident.at_token().is_none()
                    && is_empty_collection(&init)
                    && let Some(name) = ident.name()
                {
                    empties.insert(name.text().to_string());
                }
                stmt.initializer()
            }
            ast::Stmt::Item(_) => None,
        };
        // A `let` initializer macro (`let expected: i32 = todo!(..)`) is the
        // unfinished-stub shape RIPR-SPEC-0197's stub reading already names
        // with its own note, so only a statement-position macro counts.
        let initializer_macro = matches!(statement, ast::Stmt::LetStmt(_))
            && matches!(expression, Some(ast::Expr::MacroExpr(_)));
        if let Some(expression) = expression
            && !initializer_macro
            && !cfg_gated
            && always_fails(&expression, &empties, none_is_option)
        {
            return Some(statement_text(statement.syntax()));
        }
        // Anything after a possible early exit may never run.
        if can_exit_early(statement.syntax()) {
            return None;
        }
    }
    let tail = list.tail_expr()?;
    (!has_cfg_attribute(tail.syntax()) && always_fails(&tail, &empties, none_is_option))
        .then(|| statement_text(tail.syntax()))
}

/// Whether `node` holds a `return`, `?`, `break`, `continue`, a `let ... else`
/// or a macro token tree with a `return` or `?` token. Deliberately wide.
fn can_exit_early(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.descendants_with_tokens().any(|element| {
        matches!(
            element.kind(),
            SyntaxKind::RETURN_EXPR
                | SyntaxKind::TRY_EXPR
                | SyntaxKind::BREAK_EXPR
                | SyntaxKind::CONTINUE_EXPR
                | SyntaxKind::LET_ELSE
        ) || element
            .as_token()
            .is_some_and(|token| matches!(token.text(), "return" | "?" | "break" | "continue"))
    })
}

/// Whether `node` carries a `#[cfg(..)]` or `#[cfg_attr(..)]` attribute.
fn has_cfg_attribute(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.descendants().filter_map(ast::Attr::cast).any(|attr| {
        let text = attr.syntax().text().to_string();
        let text = text.trim_start_matches(['#', '!', '[', ' ']);
        text.starts_with("cfg(") || text.starts_with("cfg_attr(") || text.starts_with("cfg ")
    })
}

/// Whether the file declares or imports its own `None`, so an unqualified
/// `None` may not be `Option::None`.
fn file_shadows_none(node: &ra_ap_syntax::SyntaxNode) -> bool {
    let root = node.ancestors().last().unwrap_or_else(|| node.clone());
    root.descendants().any(|node| {
        if let Some(variant) = ast::Variant::cast(node.clone()) {
            return variant.name().is_some_and(|name| name.text() == "None");
        }
        if let Some(item) = ast::Const::cast(node.clone()) {
            return item.name().is_some_and(|name| name.text() == "None");
        }
        if let Some(item) = ast::Static::cast(node.clone()) {
            return item.name().is_some_and(|name| name.text() == "None");
        }
        if let Some(item) = ast::Fn::cast(node.clone()) {
            return item.name().is_some_and(|name| name.text() == "None");
        }
        if let Some(tree) = ast::UseTree::cast(node) {
            let last = tree
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref());
            let renamed = tree
                .rename()
                .and_then(|rename| rename.name())
                .map(|name| name.text().to_string());
            return renamed.map_or_else(
                || last.is_some_and(|name| name.text() == "None"),
                |name| name == "None",
            );
        }
        false
    })
}

fn statement_text(node: &ra_ap_syntax::SyntaxNode) -> String {
    let text = node.text().to_string();
    let text = text.trim().trim_end_matches(';');
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn always_fails(expression: &ast::Expr, empties: &BTreeSet<String>, none_is_option: bool) -> bool {
    match expression {
        ast::Expr::MacroExpr(call) => call
            .macro_call()
            .is_some_and(|call| macro_always_fails(&call)),
        ast::Expr::MethodCallExpr(call) => {
            let Some(name) = call.name_ref() else {
                return false;
            };
            match name.text() {
                "unwrap" => {
                    call.arg_list()
                        .is_some_and(|args| args.args().next().is_none())
                        && none_is_option
                        && receiver_is_none(call.receiver())
                }
                "expect" => none_is_option && receiver_is_none(call.receiver()),
                _ => false,
            }
        }
        ast::Expr::IndexExpr(index) => {
            let literal_index = index.index().is_some_and(|inner| plain_integer(&inner));
            let empty_base = match index.base() {
                Some(ast::Expr::PathExpr(path)) => {
                    let text = path.syntax().text().to_string();
                    empties.contains(text.trim())
                }
                Some(base) => is_empty_collection(&base),
                None => false,
            };
            literal_index && empty_base
        }
        ast::Expr::ParenExpr(paren) => paren
            .expr()
            .is_some_and(|inner| always_fails(&inner, empties, none_is_option)),
        _ => false,
    }
}

fn receiver_is_none(receiver: Option<ast::Expr>) -> bool {
    let Some(ast::Expr::PathExpr(path)) = receiver else {
        return false;
    };
    let Some(segment) = path.path().and_then(|path| {
        let single = path.qualifier().is_none();
        single.then(|| path.segment()).flatten()
    }) else {
        return false;
    };
    segment.name_ref().is_some_and(|name| name.text() == "None")
}

/// `vec![]` or an empty array literal `[]`.
fn is_empty_collection(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::ArrayExpr(array) => {
            array.exprs().next().is_none() && array.semicolon_token().is_none()
        }
        ast::Expr::MacroExpr(call) => call.macro_call().is_some_and(|call| {
            call.path()
                .is_some_and(|path| path.syntax().text() == "vec")
                && call.token_tree().is_some_and(|tree| {
                    let tokens = operand_tokens(&tree);
                    tokens.len() == 2
                })
        }),
        _ => false,
    }
}

fn plain_integer(expression: &ast::Expr) -> bool {
    matches!(expression, ast::Expr::Literal(literal)
        if matches!(literal.kind(), ast::LiteralKind::IntNumber(_)))
}

fn macro_always_fails(call: &ast::MacroCall) -> bool {
    let Some(path) = call.path() else {
        return false;
    };
    let path = path.syntax().text().to_string();
    let Some(tree) = call.token_tree() else {
        return false;
    };
    match path.as_str() {
        "panic" | "todo" | "unimplemented" | "unreachable" => true,
        "assert" => {
            let arguments = split_arguments(&tree);
            arguments.first().is_some_and(|first| {
                let text: Vec<&str> = first.iter().map(|token| token.text()).collect();
                text == ["false"] || text == ["!", "true"]
            })
        }
        "assert_eq" | "assert_ne" => {
            let arguments = split_arguments(&tree);
            let (Some(left), Some(right)) = (arguments.first(), arguments.get(1)) else {
                return false;
            };
            let (Some(left), Some(right)) = (literal(left), literal(right)) else {
                return false;
            };
            match (left, right) {
                (Literal::Int(a), Literal::Int(b)) => (a != b) == (path == "assert_eq"),
                (Literal::Text(a), Literal::Text(b)) => (a != b) == (path == "assert_eq"),
                (Literal::Bool(a), Literal::Bool(b)) => (a != b) == (path == "assert_eq"),
                _ => false,
            }
        }
        _ => false,
    }
}

enum Literal {
    Int(i128),
    Text(String),
    Bool(bool),
}

/// A plain decimal integer (optionally negated, optionally suffixed), a
/// string without escapes or raw/byte prefixes, or `true`/`false`. Anything
/// else (hex, floats, escapes, expressions) is not read.
fn literal(tokens: &[ra_ap_syntax::SyntaxToken]) -> Option<Literal> {
    let texts: Vec<&str> = tokens.iter().map(|token| token.text()).collect();
    match texts.as_slice() {
        ["true"] => Some(Literal::Bool(true)),
        ["false"] => Some(Literal::Bool(false)),
        [text] if tokens[0].kind() == SyntaxKind::STRING => {
            let inner = text.strip_prefix('"')?.strip_suffix('"')?;
            (!inner.contains(['\\', '"'])).then(|| Literal::Text(inner.to_string()))
        }
        [text] if tokens[0].kind() == SyntaxKind::INT_NUMBER => Some(Literal::Int(integer(text)?)),
        ["-", text] if tokens[1].kind() == SyntaxKind::INT_NUMBER => {
            Some(Literal::Int(-integer(text)?))
        }
        _ => None,
    }
}

fn integer(text: &str) -> Option<i128> {
    let digits = text.find(['i', 'u']).map_or(text, |at| &text[..at]);
    let digits = digits.trim_end_matches('_');
    if digits.is_empty()
        || !digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'_')
    {
        return None;
    }
    digits.replace('_', "").parse().ok()
}

/// The top-level comma-separated arguments of a macro token tree.
fn split_arguments(tree: &ast::TokenTree) -> Vec<Vec<ra_ap_syntax::SyntaxToken>> {
    let tokens = operand_tokens(tree);
    let inner = tokens
        .get(1..tokens.len().saturating_sub(1))
        .unwrap_or_default();
    let mut arguments = vec![Vec::new()];
    let mut depth = 0usize;
    for token in inner {
        match token.text() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "," if depth == 0 => {
                arguments.push(Vec::new());
                continue;
            }
            _ => {}
        }
        if let Some(last) = arguments.last_mut() {
            last.push(token.clone());
        }
    }
    arguments
}
