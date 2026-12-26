//! #21814: the condition a changed comparison replaced, read from the diff.
//!
//! `ripr check` knows both sides of the change; the stub producer sees only
//! the new source. This module names the old side in the form
//! `ripr agent stub --was` takes: the old comparison, or `false`/`true` when
//! the condition was added. It answers [`OldSide::Unknown`] unless the diff
//! settles it, and a caller then shows no input value, because the new
//! boundary may not separate the two versions.

use super::super::seams::{RepoSeam, SeamKind};
use super::super::syntax::parse_clean_source_file;
use super::one_line;
use super::separating::parse_condition;
use ra_ap_syntax::ast::{self, HasLoopBody, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode};
use std::collections::BTreeSet;

/// What the diff says about the condition a seam's comparison replaced.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum OldSide {
    /// Not established.
    Unknown,
    /// The whole function is new, or the seam is no condition: the boundary
    /// value is the input to try.
    NoOldCode,
    /// The replaced condition, as `--was` takes it.
    Was(String),
}

/// The parts of one finding and its diff that name the old condition.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConditionChange<'a> {
    pub(crate) before: Option<&'a str>,
    /// The old line's condition, when `before` is the whole old line.
    pub(crate) before_condition: Option<&'a str>,
    pub(crate) after: Option<&'a str>,
    /// The changed constant, when the finding is about its declaration.
    pub(crate) constant: Option<&'a str>,
    /// The file's added lines, and its removed lines as `(line, text)` at
    /// their place in the new file. `None` when the diff is not at hand.
    pub(crate) lines: Option<(&'a BTreeSet<usize>, &'a [(usize, String)])>,
}

/// The old side of `seam` for one finding's change.
pub(crate) fn old_side(change: ConditionChange<'_>, seam: &RepoSeam, source: &str) -> OldSide {
    if seam.kind() != SeamKind::PredicateBoundary {
        return OldSide::NoOldCode;
    }
    if let Some(name) = change.constant {
        return change
            .before
            .and_then(|before| with_old_constant(seam, name, before))
            .map_or(OldSide::Unknown, OldSide::Was);
    }
    // An old line that held no condition may be code the change now guards.
    change
        .before
        .and_then(|before| replaced(change, seam, before))
        .map(OldSide::Was)
        .or_else(|| added(change, seam, source))
        .unwrap_or(OldSide::Unknown)
}

/// The seam's condition with the changed constant spelled as its old value.
fn with_old_constant(seam: &RepoSeam, name: &str, before: &str) -> Option<String> {
    if crate::domain::declared_const_name(before) != Some(name) {
        return None;
    }
    let parse = parse_clean_source_file(before.trim())?;
    let value = parse.tree().syntax().children().find_map(|item| {
        ast::Const::cast(item.clone())
            .and_then(|item| item.body())
            .or_else(|| ast::Static::cast(item).and_then(|item| item.body()))
    })?;
    let simple = match &value {
        ast::Expr::Literal(_) => true,
        ast::Expr::PrefixExpr(prefix) => matches!(prefix.expr(), Some(ast::Expr::Literal(_))),
        _ => false,
    };
    let condition = condition_in(seam.expression())?;
    let mut text = condition.syntax().text().to_string();
    let start = condition.syntax().text_range().start();
    let reads = condition
        .syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|path| path.syntax().text() == name)
        .map(|path| path.syntax().text_range() - start)
        .collect::<Vec<_>>();
    if !simple || reads.is_empty() {
        return None;
    }
    for range in reads.into_iter().rev() {
        text.replace_range(
            std::ops::Range::<usize>::from(range),
            &value.syntax().text().to_string(),
        );
    }
    was_text(&text)
}

/// The old operand at the seam's place, for a changed line with an old side.
fn replaced(change: ConditionChange<'_>, seam: &RepoSeam, before: &str) -> Option<String> {
    let new = condition_in(change.after?)?;
    let old = condition_in(before).or_else(|| change.before_condition.and_then(condition_in))?;
    // A bare call or name on the old line may be the value the change now
    // puts behind the condition, not a condition.
    let compares = match &old {
        ast::Expr::BinExpr(binary) => matches!(
            binary.op_kind(),
            Some(ast::BinaryOp::CmpOp(_) | ast::BinaryOp::LogicOp(_))
        ),
        ast::Expr::PrefixExpr(prefix) => prefix.op_kind() == Some(ast::UnaryOp::Not),
        _ => {
            change.before_condition.is_some()
                || before
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .any(|word| matches!(word, "if" | "while"))
        }
    };
    if !compares {
        return None;
    }
    let target = squash(condition_in(seam.expression())?.syntax());
    aligned(Some(&old), &new, &target).and_then(|text| was_text(&text))
}

/// `old`'s part that `target`, one operand of `new`, replaced: the matching
/// operand, or the neutral value of the `&&`/`||` it was added to.
fn aligned(old: Option<&ast::Expr>, new: &ast::Expr, target: &str) -> Option<String> {
    let new = unwrapped(new.clone());
    let old = old.cloned().map(unwrapped);
    if squash(new.syntax()) == target {
        return old.map(|old| old.syntax().text().to_string());
    }
    if let ast::Expr::PrefixExpr(prefix) = &new
        && prefix.op_kind() == Some(ast::UnaryOp::Not)
    {
        let ast::Expr::PrefixExpr(before) = old? else {
            return None;
        };
        return (before.op_kind() == Some(ast::UnaryOp::Not))
            .then(|| aligned(Some(&before.expr()?), &prefix.expr()?, target))
            .flatten();
    }
    let op = logic_op(&new)?;
    let mut after = operands(&new, op);
    let mut before = operands(&old?, op);
    // An operand present on both sides did not change.
    after.retain(|operand| {
        let text = squash(operand.syntax());
        match before.iter().position(|kept| squash(kept.syntax()) == text) {
            Some(at) => {
                before.remove(at);
                false
            }
            None => true,
        }
    });
    let [changed] = after.as_slice() else {
        return None;
    };
    match before.as_slice() {
        // The operand was added: `&& true` and `|| false` change nothing.
        [] => (squash(unwrapped(changed.clone()).syntax()) == target)
            .then(|| (op == ast::LogicOp::And).to_string()),
        [before] => aligned(Some(before), changed, target),
        _ => None,
    }
}

/// The old side of a condition that replaced no other condition.
fn added(change: ConditionChange<'_>, seam: &RepoSeam, source: &str) -> Option<OldSide> {
    let (added, removed) = change.lines?;
    let parse = parse_clean_source_file(source)?;
    let offset = ra_ap_syntax::TextSize::try_from(seam.byte_offset()).ok()?;
    let target = squash(condition_in(seam.expression())?.syntax());
    let lines = |node: &SyntaxNode| {
        let range = node.text_range();
        let line = |at: ra_ap_syntax::TextSize| {
            source
                .get(..usize::from(at))
                .map_or(1, |head| head.matches('\n').count() + 1)
        };
        line(range.start())..=line(range.end())
    };
    let is_added = |node: &SyntaxNode| {
        source
            .lines()
            .enumerate()
            .skip(lines(node).start() - 1)
            .take(lines(node).count())
            .all(|(index, text)| text.trim().is_empty() || added.contains(&(index + 1)))
    };
    let node = parse
        .tree()
        .syntax()
        .descendants()
        .filter(|node| {
            node.text_range().contains_inclusive(offset)
                && ast::Expr::can_cast(node.kind())
                && squash(node) == target
        })
        .min_by_key(|node| node.text_range().len())?;
    let owner = node.ancestors().find_map(ast::Fn::cast)?;
    if is_added(owner.syntax()) {
        // A rewritten or moved function has an old side this cannot read.
        let name = owner.name()?.text().to_string();
        let rewritten = removed.iter().any(|(_, text)| {
            let words = text
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>();
            words.windows(2).any(|pair| pair == ["fn", name.as_str()])
        });
        return (!rewritten).then_some(OldSide::NoOldCode);
    }
    let span = lines(owner.syntax());
    let removed = removed
        .iter()
        .filter(|(line, _)| (*span.start()..=span.end() + 1).contains(line))
        .map(|(_, text)| text.trim())
        .collect::<Vec<_>>();
    // A removed condition may be this one's old form, written elsewhere.
    if !is_added(&node) || removed.iter().any(|text| holds_condition(text)) {
        return None;
    }
    // Whether the code a branch holds was there before the change.
    let kept = |block: &ast::BlockExpr| -> Option<bool> {
        let list = block.stmt_list()?;
        let body = list
            .syntax()
            .children()
            .filter(|child| ast::Stmt::can_cast(child.kind()) || ast::Expr::can_cast(child.kind()))
            .collect::<Vec<_>>();
        if body.is_empty() {
            return Some(false);
        }
        let old = body
            .iter()
            .filter(|child| {
                !is_added(child)
                    || child
                        .text()
                        .to_string()
                        .lines()
                        .all(|line| removed.contains(&line.trim()))
            })
            .count();
        match old {
            0 => Some(false),
            all if all == body.len() => Some(true),
            _ => None,
        }
    };
    let mut negated = false;
    let mut child = node;
    let was = loop {
        let parent = child.parent()?;
        if let Some(prefix) = ast::PrefixExpr::cast(parent.clone()) {
            if prefix.op_kind()? != ast::UnaryOp::Not {
                return None;
            }
            negated = !negated;
        } else if let Some(binary) = ast::BinExpr::cast(parent.clone()) {
            let Some(ast::BinaryOp::LogicOp(op)) = binary.op_kind() else {
                return None;
            };
            let other = [binary.lhs()?, binary.rhs()?]
                .into_iter()
                .find(|side| *side.syntax() != child)?;
            if !is_added(other.syntax()) {
                break op == ast::LogicOp::And;
            }
        } else if let Some(branch) = ast::IfExpr::cast(parent.clone()) {
            if *branch.condition()?.syntax() != child || !added.contains(lines(&parent).start()) {
                return None;
            }
            // Wrapping code that already ran makes the condition an old
            // `true`; new code behind it makes it an old `false`.
            let chained = parent.parent().and_then(ast::IfExpr::cast).is_some();
            break match (kept(&branch.then_branch()?)?, branch.else_branch()) {
                (then, None) => then,
                (false, Some(_)) if chained => false,
                (then, Some(ast::ElseBranch::Block(block))) if then != kept(&block)? => then,
                _ => return None,
            };
        } else if ast::MatchGuard::can_cast(parent.kind()) {
            if !is_added(&parent.parent()?) {
                return None;
            }
            break false;
        } else if !ast::ParenExpr::can_cast(parent.kind()) {
            return None;
        }
        child = parent;
    };
    Some(OldSide::Was((was != negated).to_string()))
}

/// Whether removed code may decide something: a branch, a comparison or a
/// boolean operator.
fn holds_condition(text: &str) -> bool {
    let text = crate::analysis::mask_comments_and_strings(text)
        .replace("->", "")
        .replace("=>", "");
    let word = |wanted: &str| {
        text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == wanted)
    };
    [
        "if",
        "while",
        "match",
        "matches",
        "then",
        "then_some",
        "filter",
    ]
    .iter()
    .any(|name| word(name))
        || ["<", ">", "==", "!=", "&&", "||", "?"]
            .iter()
            .any(|operator| text.contains(operator))
}

/// The condition `text` holds: a bare expression, the head of an `if` or
/// `while`, the value of a `let` or `return`, or one operand line of a longer
/// condition. A changed line may open a block it does not close.
fn condition_in(text: &str) -> Option<ast::Expr> {
    let mut text = text.trim();
    for lead in ["}", "else ", "&&", "||"] {
        text = text.strip_prefix(lead).unwrap_or(text).trim_start();
    }
    let parsed = parse_condition(text.trim_end_matches([',', ';'])).or_else(|| {
        ["", "}", "{}"].iter().find_map(|close| {
            let parse = parse_clean_source_file(&format!("fn ripr_probe() {{ {text}{close}\n }}"))?;
            let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
            let list = function.body()?.stmt_list()?;
            let mut statements = list.statements();
            match (statements.next(), statements.next(), list.tail_expr()) {
                (None, None, Some(tail)) => Some(tail),
                (Some(ast::Stmt::ExprStmt(statement)), None, None) => statement.expr(),
                (Some(ast::Stmt::LetStmt(statement)), None, None) => statement.initializer(),
                _ => None,
            }
        })
    })?;
    match unwrapped(parsed) {
        ast::Expr::IfExpr(branch) => branch.condition(),
        ast::Expr::WhileExpr(repeat) => repeat.loop_body().and(repeat.condition()),
        ast::Expr::ReturnExpr(result) => result.expr(),
        ast::Expr::MatchExpr(_) | ast::Expr::BlockExpr(_) | ast::Expr::MacroExpr(_) => None,
        other => Some(other),
    }
    .map(unwrapped)
}

fn unwrapped(mut expr: ast::Expr) -> ast::Expr {
    while let ast::Expr::ParenExpr(paren) = &expr {
        match paren.expr() {
            Some(inner) => expr = inner,
            None => break,
        }
    }
    expr
}

fn logic_op(expr: &ast::Expr) -> Option<ast::LogicOp> {
    let ast::Expr::BinExpr(binary) = expr else {
        return None;
    };
    match binary.op_kind()? {
        ast::BinaryOp::LogicOp(op) => Some(op),
        _ => None,
    }
}

/// The operands of a chain of one `&&` or `||`.
fn operands(expr: &ast::Expr, op: ast::LogicOp) -> Vec<ast::Expr> {
    let expr = unwrapped(expr.clone());
    if logic_op(&expr) == Some(op)
        && let ast::Expr::BinExpr(binary) = &expr
        && let (Some(lhs), Some(rhs)) = (binary.lhs(), binary.rhs())
    {
        let mut all = operands(&lhs, op);
        all.extend(operands(&rhs, op));
        return all;
    }
    vec![expr]
}

/// `text` as one `--was` value. A string literal over several lines would
/// change when joined, so it names nothing.
fn was_text(text: &str) -> Option<String> {
    (!(text.contains('\n') && text.contains('"')))
        .then(|| one_line(text))
        .filter(|text| parse_condition(text).is_some())
}

/// The node's text without whitespace or comments.
fn squash(node: &SyntaxNode) -> String {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
        .map(|token| token.text().to_string())
        .collect()
}
