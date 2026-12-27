//! The operand a change dropped from an `&&` or `||` chain (#20470).
//!
//! `ripr agent stub` reads the current source only, so a stub for
//! `self.glob == other.glob && self.opts == other.opts` edited to
//! `self.glob == other.glob` quoted the operand that stayed and never said
//! that `self.opts` is what tells the two versions apart. This module compares
//! the owner with its old text and names the operands that went away.
//!
//! The claim is textual and narrow: the old function, token for token, is the
//! new one with a run of operands added to one chain. Any other difference
//! answers `None`.

use super::{ChangedFile, reconstruct_old_lines_with_origins};
use ra_ap_syntax::{
    AstNode, NodeOrToken, SyntaxNode, SyntaxToken, TextRange,
    ast::{self, BinaryOp, HasName, LogicOp},
};

/// Operands one edit removed from a chain, and those it kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DroppedOperands {
    /// `&&` or `||`.
    pub(crate) op: &'static str,
    pub(crate) dropped: Vec<String>,
    /// The operands evaluated before the dropped ones.
    pub(crate) kept_before: Vec<String>,
    /// The operands the old code evaluated only when the dropped ones let it.
    pub(crate) kept_after: Vec<String>,
    /// Where the kept operands start and end among the new function's tokens.
    at: std::ops::Range<usize>,
}

impl DroppedOperands {
    /// The inputs that tell the two versions apart. With `&&` the condition
    /// differs only where a dropped operand is false and every kept one is
    /// true; with `||` the values swap. An operand after the dropped ones was
    /// not evaluated there at all, so it may also panic now: for
    /// `b != 0 && a / b > 2` that is the only difference there is.
    pub(crate) fn choice(&self) -> String {
        let (kept_value, dropped_value) = if self.op == "&&" {
            ("true", "false")
        } else {
            ("false", "true")
        };
        let state = |operands: &[String], value: &str| {
            let verb = if operands.len() == 1 { "is" } else { "are" };
            format!("{} {verb} {value}", quoted(operands))
        };
        let mut parts = vec![match self.dropped.as_slice() {
            [only] => format!("`{only}` is {dropped_value}"),
            several => format!("one of {} is {dropped_value}", quoted(several)),
        }];
        if !self.kept_before.is_empty() {
            parts.push(state(&self.kept_before, kept_value));
        }
        if !self.kept_after.is_empty() {
            let value = format!("{kept_value} or panics");
            parts.push(match self.kept_after.as_slice() {
                [only] => state(std::slice::from_ref(only), &value),
                several => format!("each of {} is {value}", quoted(several)),
            });
        }
        parts.join(" and ")
    }

    /// What the change did and which inputs a test has to choose.
    pub(crate) fn note(&self) -> String {
        let skipped = if self.kept_after.is_empty() {
            String::new()
        } else {
            format!(
                "; the code before the change did not evaluate {} there",
                quoted(&self.kept_after)
            )
        };
        format!(
            "the change dropped {} from the `{}` condition: choose inputs where {}{skipped}",
            quoted(&self.dropped),
            self.op,
            self.choice(),
        )
    }
}

fn quoted(operands: &[String]) -> String {
    operands
        .iter()
        .map(|operand| format!("`{operand}`"))
        .collect::<Vec<_>>()
        .join(" and ")
}

/// The operands `changed` dropped from a chain in the function `owner` that
/// encloses `line` of `new_source`, when `seam_expression` belongs to what
/// the chain became. `None` for every other edit, and when the old function
/// is not the only candidate.
pub(crate) fn dropped_operands(
    new_source: &str,
    changed: &ChangedFile,
    owner: &str,
    line: usize,
    seam_expression: &str,
) -> Option<DroppedOperands> {
    let new_parse = crate::analysis::syntax::parse_clean_source_file(new_source)?;
    let new_root = new_parse.tree().syntax().clone();
    let new_fn = functions_named(&new_root, owner)
        .filter(|function| line_span(new_source, function).contains(&line))
        .last()?;
    let old_source = reconstruct_old_lines_with_origins(new_source, changed)?
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n");
    let old_parse = crate::analysis::syntax::parse_clean_source_file(&old_source)?;
    let old_root = old_parse.tree().syntax().clone();

    let new_tokens = tokens(&new_fn, &[]);
    let old_fns: Vec<SyntaxNode> = functions_named(&old_root, owner).collect();
    // An old function that already read this way is the owner's own earlier
    // text or a twin's; either way the change dropped nothing here.
    if old_fns.iter().any(|old| tokens(old, &[]) == new_tokens) {
        return None;
    }
    let mut found: Option<DroppedOperands> = None;
    for old_fn in &old_fns {
        // A function the change left alone is not this one's old text.
        let old_tokens = tokens(old_fn, &[]);
        if functions_named(&new_root, owner).any(|new| tokens(&new, &[]) == old_tokens) {
            continue;
        }
        for candidate in dropped_from(old_fn, &new_tokens) {
            match &found {
                Some(earlier) if *earlier != candidate => return None,
                _ => found = Some(candidate),
            }
        }
    }
    found
        .filter(|found| seam_reads_the_chain(new_source, &new_fn, line, seam_expression, &found.at))
}

/// Whether the seam at `line` is on the condition the kept operands form: its
/// tokens sit there, inside it or around it. A shared name is not enough;
/// `max > 9` one line above `x` is another condition.
fn seam_reads_the_chain(
    source: &str,
    function: &SyntaxNode,
    line: usize,
    seam_expression: &str,
    chain: &std::ops::Range<usize>,
) -> bool {
    let seam = squeezed(seam_expression);
    if seam.is_empty() {
        return false;
    }
    let code = code_tokens(function);
    (0..code.len()).any(|start| {
        let mut read = String::new();
        for (end, token) in code.iter().enumerate().skip(start) {
            read.push_str(&squeezed(token.text()));
            if read.len() >= seam.len() {
                return read == seam
                    && start < chain.end
                    && chain.start <= end
                    && (line_at(source, code[start].text_range().start().into())
                        ..=line_at(source, token.text_range().end().into()))
                        .contains(&line);
            }
        }
        false
    })
}

/// Every way to drop one contiguous run of operands from one chain of
/// `old_fn` that leaves exactly `new_tokens`.
fn dropped_from(old_fn: &SyntaxNode, new_tokens: &[String]) -> Vec<DroppedOperands> {
    let mut found = Vec::new();
    for chain in old_fn.descendants().filter_map(ast::BinExpr::cast) {
        let Some(op) = logic_op(&chain) else {
            continue;
        };
        // Only the whole chain: `a && b` inside `a && b && c` is part of it.
        let nested = chain
            .syntax()
            .parent()
            .and_then(ast::BinExpr::cast)
            .is_some_and(|parent| logic_op(&parent) == Some(op));
        if nested {
            continue;
        }
        let mut operands = Vec::new();
        if !flatten(&chain, op, &mut operands) {
            continue;
        }
        for first in 0..operands.len() {
            for last in first..operands.len() {
                if last - first + 1 == operands.len() {
                    continue;
                }
                // The run goes together with the operator that joined it to
                // what stays: the one before it, or after it at the front.
                let cut = if first == 0 {
                    TextRange::new(
                        operands[0].text_range().start(),
                        operands[last + 1].text_range().start(),
                    )
                } else {
                    TextRange::new(
                        operands[first - 1].text_range().end(),
                        operands[last].text_range().end(),
                    )
                };
                if tokens(old_fn, &[cut]) != new_tokens {
                    continue;
                }
                let text = |nodes: &[SyntaxNode]| {
                    nodes
                        .iter()
                        .map(|node| one_line(&node.text().to_string()))
                        .collect::<Vec<_>>()
                };
                // Everything before the chain is the same on both sides.
                let start = code_tokens(old_fn)
                    .iter()
                    .filter(|token| token.text_range().end() <= chain.syntax().text_range().start())
                    .count();
                let kept = tokens(chain.syntax(), &[cut]).len();
                found.push(DroppedOperands {
                    op: if op == LogicOp::And { "&&" } else { "||" },
                    dropped: text(&operands[first..=last]),
                    kept_before: text(&operands[..first]),
                    kept_after: text(&operands[last + 1..]),
                    at: start..start + kept,
                });
            }
        }
    }
    found
}

fn logic_op(expression: &ast::BinExpr) -> Option<LogicOp> {
    match expression.op_kind()? {
        BinaryOp::LogicOp(op) => Some(op),
        _ => None,
    }
}

/// The operands of a left-associative chain in source order; `false` when a
/// side is missing.
fn flatten(chain: &ast::BinExpr, op: LogicOp, operands: &mut Vec<SyntaxNode>) -> bool {
    for side in [chain.lhs(), chain.rhs()] {
        let Some(side) = side else {
            return false;
        };
        match &side {
            ast::Expr::BinExpr(inner) if logic_op(inner) == Some(op) => {
                if !flatten(inner, op, operands) {
                    return false;
                }
            }
            _ => operands.push(side.syntax().clone()),
        }
    }
    true
}

fn functions_named<'a>(
    root: &SyntaxNode,
    name: &'a str,
) -> impl Iterator<Item = SyntaxNode> + use<'a> {
    let bare = |text: &str| text.trim_start_matches("r#").to_string();
    root.descendants()
        .filter_map(ast::Fn::cast)
        .filter(move |function| {
            function
                .name()
                .is_some_and(|found| bare(found.text()) == bare(name))
        })
        .map(|function| function.syntax().clone())
}

fn line_span(source: &str, node: &SyntaxNode) -> std::ops::RangeInclusive<usize> {
    let range = node.text_range();
    line_at(source, range.start().into())..=line_at(source, range.end().into())
}

fn line_at(source: &str, offset: usize) -> usize {
    source
        .get(..offset)
        .unwrap_or(source)
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        + 1
}

/// The tokens of `node` without whitespace and comments.
fn code_tokens(node: &SyntaxNode) -> Vec<SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !token.kind().is_trivia())
        .collect()
}

/// The text of the code tokens of `node` outside the `cut` ranges.
fn tokens(node: &SyntaxNode, cut: &[TextRange]) -> Vec<String> {
    code_tokens(node)
        .into_iter()
        .filter(|token| {
            !cut.iter()
                .any(|range| range.contains_range(token.text_range()))
        })
        .map(|token| token.text().to_string())
        .collect()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

#[cfg(test)]
mod tests;
