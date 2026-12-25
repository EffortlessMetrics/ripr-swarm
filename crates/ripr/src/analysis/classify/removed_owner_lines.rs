//! Which removed lines of an owner could have decided what the old owner
//! returned (#20644).
//!
//! A whole-body tail is read from the new owner alone, so a deleted early
//! return, or a deleted `let` the old tail read, leaves the old return
//! unknown. A deleted comment, print or unused `let` does not: the old owner
//! returned its old tail, and the change is still that tail.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, SyntaxToken, ast, ast::HasName};

const PRINT_MACROS: [&str; 4] = ["println", "eprintln", "print", "eprint"];
const LEVEL_MACROS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];

/// Whether `removed`, the lines the diff removes inside an owner whose new
/// body is one tail, are an old tail with nothing before it that could
/// return, end or change that tail's value. Lines that do not read as whole
/// statements and one tail are not established, and answer `false`.
/// `owner` is the new owner's text: a line of a wrapped tail that the diff
/// keeps is not in `removed`, and may read a removed `let`.
pub(in crate::analysis) fn removes_only_inert_lines(removed: &[&str], owner: &str) -> bool {
    let source = format!("fn old() {{\n{}\n}}\n", removed.join("\n"));
    let Some(parse) = parse_clean_source_file(&source) else {
        return false;
    };
    let mut items = parse.tree().syntax().children();
    let (Some(item), None) = (items.next(), items.next()) else {
        return false;
    };
    let Some(list) = ast::Fn::cast(item)
        .and_then(|function| function.body())
        .and_then(|body| body.stmt_list())
    else {
        return false;
    };
    let Some(tail) = list.tail_expr() else {
        return false;
    };
    list.statements()
        .all(|statement| statement_is_inert(&statement, tail.syntax(), owner))
}

fn statement_is_inert(statement: &ast::Stmt, tail: &SyntaxNode, owner: &str) -> bool {
    match statement {
        ast::Stmt::ExprStmt(statement) => match statement.expr() {
            Some(ast::Expr::MacroExpr(expr)) => {
                expr.macro_call().is_some_and(|call| print_is_inert(&call))
            }
            _ => false,
        },
        ast::Stmt::LetStmt(statement) => {
            let Some(ast::Pat::IdentPat(pattern)) = statement.pat() else {
                return false;
            };
            let (Some(name), Some(value), None) = (
                pattern.name(),
                statement.initializer(),
                statement.let_else(),
            ) else {
                return false;
            };
            value_is_plain(value.syntax())
                && !owner.contains(name.text())
                && !tokens(tail).any(|token| mentions(&token, name.text()))
        }
        ast::Stmt::Item(_) => false,
    }
}

/// `println!(..)` and its siblings, `log::info!(..)` and `tracing::info!(..)`.
/// A bare `info!` may be any macro, one that returns included.
fn print_is_inert(call: &ast::MacroCall) -> bool {
    let Some(path) = call.path().map(|path| path.syntax().text().to_string()) else {
        return false;
    };
    let known = PRINT_MACROS.contains(&path.as_str())
        || path
            .strip_prefix("log::")
            .or_else(|| path.strip_prefix("tracing::"))
            .is_some_and(|level| LEVEL_MACROS.contains(&level));
    // Arguments that call, assign, return or hold a block may do more than
    // print. The macro's own delimiters are the first and last token.
    known
        && call.token_tree().is_some_and(|tree| {
            let arguments: Vec<_> = tokens(tree.syntax()).collect();
            arguments
                .get(1..arguments.len().saturating_sub(1))
                .is_some_and(|inner| inner.iter().all(token_is_plain))
        })
}

fn value_is_plain(value: &SyntaxNode) -> bool {
    tokens(value).all(|token| token_is_plain(&token))
}

/// A token of an expression that only reads: no call, block, index, macro,
/// assignment or jump.
fn token_is_plain(token: &SyntaxToken) -> bool {
    !matches!(
        token.kind(),
        SyntaxKind::L_PAREN
            | SyntaxKind::L_CURLY
            | SyntaxKind::L_BRACK
            | SyntaxKind::BANG
            | SyntaxKind::QUESTION
            | SyntaxKind::PIPE
            | SyntaxKind::SLASH
            | SyntaxKind::PERCENT
            | SyntaxKind::RETURN_KW
            | SyntaxKind::BREAK_KW
            | SyntaxKind::CONTINUE_KW
            | SyntaxKind::MUT_KW
    )
}

/// Whether `token` names `name`, inline format arguments included.
fn mentions(token: &SyntaxToken, name: &str) -> bool {
    match token.kind() {
        SyntaxKind::STRING => token.text().contains(name),
        _ => token.text() == name,
    }
}

fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
}

#[cfg(test)]
mod tests {
    use super::removes_only_inert_lines;

    const OWNER: &str = "fn big(&self) -> bool {\n    self.0 >= 10\n}";

    #[test]
    fn lines_that_cannot_decide_the_return_are_inert() {
        for lines in [
            &["self.0 > 10"][..],
            &["", "self.0 > 10"],
            &["self.0", "    > 10"],
            &["// ten is not big", "", "self.0 > 10"],
            &["println!(\"checking {}\", self.0);", "self.0 > 10"],
            &["log::debug!(\"checking\");", "self.0 > 10"],
            &["let unused = self.0 + 1;", "self.0 > 10"],
        ] {
            assert!(removes_only_inert_lines(lines, OWNER), "{lines:?}");
        }
    }

    #[test]
    fn lines_that_may_decide_the_return_are_not_inert() {
        for lines in [
            &["if self.0 == 10 {", "return true;", "}", "self.0 > 10"][..],
            &["let q = self.0 + 1;", "q > 10"],
            &["let q = self.0 + 1;", "format!(\"{q}\")"],
            &["let next = self.bump();", "self.0 > 10"],
            &["let part = 10 / self.0;", "self.0 > 10"],
            &["let first = parse(text)?;", "self.0 > 10"],
            &[
                "let Some(value) = self.1 else { return true };",
                "self.0 > 10",
            ],
            &["self.0 += 1;", "self.0 > 10"],
            &["println!(\"{}\", self.bump());", "self.0 > 10"],
            // A bare level macro may be any macro.
            &["debug!(\"checking\");", "self.0 > 10"],
            &["assert!(self.0 != 10);", "self.0 > 10"],
            // No whole statement, or no tail.
            &["if self.0 == 10 {", "self.0 > 10"],
            &["return self.0 > 10;"],
            &[],
        ] {
            assert!(!removes_only_inert_lines(lines, OWNER), "{lines:?}");
        }
    }

    #[test]
    fn a_removed_let_that_a_kept_tail_line_reads_is_not_inert() {
        let owner = "fn over(limit: u64, x: u64) -> bool {\n    limit\n        <= x\n}";
        let removed = ["let limit = limit + 1;", "* x"];
        assert!(removes_only_inert_lines(&removed, OWNER));
        assert!(!removes_only_inert_lines(&removed, owner));
    }
}
