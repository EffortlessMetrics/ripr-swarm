//! #20250: a statement that an edit also re-wraps is not one edit per line.
//!
//! Adding one call to `a.chars().filter(..).collect()` makes rustfmt split
//! the chain, and Git then reports every physical line of the statement as
//! added. Had the old statement already been wrapped the way the new one is,
//! the diff would hold only the added call. This module recovers that
//! reading: inside one replacement block it compares the parser's tokens of
//! the old and the new text and names the lines that hold only tokens both
//! sides share. Those lines seed no probe; every line that holds a changed
//! token keeps its own.
//!
//! A line is named only when all of this holds:
//!
//! - both files parse without error;
//! - the block sits in a function body on both sides, and its removed and
//!   added runs differ in length (an even block is paired line by line);
//! - whole statements pair by position when both sides hold the same number
//!   of them; otherwise the block is compared as one run of tokens;
//! - only the tokens before the first and after the last difference count as
//!   shared, so a line between two edits keeps its probe;
//! - a changed line is left that the seeding loop reads. A deletion leaves
//!   no changed token on the new side, so the line it was cut from stays. An
//!   edit in an attribute or a `use`, or only on `} else {` or closers,
//!   seeds nothing itself, so its whole block is left as it was;
//! - it is not the `pattern =>` line of a match arm whose body starts on a
//!   later line and holds the edit: that line carries the arm's finding
//!   (RIPR-SPEC-0122);
//! - no line of the statement sits in a macro that can read tokens or source
//!   position.

use crate::analysis::diff::ChangedFile;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, ast};
use std::collections::BTreeSet;
use std::ops::{Range, RangeInclusive};

/// New-side and old-side line numbers (1-based) that hold only tokens an
/// edited statement kept.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct UnchangedStatementLines {
    pub(super) added: BTreeSet<usize>,
    pub(super) removed: BTreeSet<usize>,
}

pub(super) fn unchanged_statement_lines(
    changed: &ChangedFile,
    new_source: &str,
    old_source: &str,
    opaque_new: &dyn Fn(usize) -> bool,
    opaque_old: &dyn Fn(usize) -> bool,
) -> UnchangedStatementLines {
    let mut result = UnchangedStatementLines::default();
    let blocks = changed.uneven_replacement_blocks();
    if blocks.is_empty() {
        return result;
    }
    let (Some(new), Some(old)) = (Side::of(new_source), Side::of(old_source)) else {
        return result;
    };
    for (added, removed) in blocks {
        let (Some(new_lines), Some(old_lines)) = (
            line_run(added.iter().copied()),
            line_run(removed.iter().map(|line| line.line)),
        ) else {
            continue;
        };
        let (Some(new_segments), Some(old_segments)) =
            (new.segments(&new_lines), old.segments(&old_lines))
        else {
            continue;
        };
        let mut block = UnchangedStatementLines::default();
        let mut kept = UnchangedStatementLines::default();
        let mut readable = true;
        for (new_tokens, old_tokens) in paired(new_segments, old_segments) {
            let touches = |tokens: &[Token], opaque: &dyn Fn(usize) -> bool| {
                tokens.iter().any(|token| token.lines.clone().any(opaque))
            };
            block.added.extend(all_lines(&new_tokens));
            block.removed.extend(all_lines(&old_tokens));
            let lines = if touches(&new_tokens, opaque_new) || touches(&old_tokens, opaque_old) {
                Some((all_lines(&new_tokens), all_lines(&old_tokens)))
            } else {
                edited_lines(&new, &new_tokens, &old_tokens)
            };
            let Some((added, removed)) = lines else {
                readable = false;
                break;
            };
            kept.added.extend(added);
            kept.removed.extend(removed);
        }
        // Statements can share a line, so a line is unchanged only when no
        // statement of the block changed on it.
        if readable {
            result.added.extend(&block.added - &kept.added);
            result.removed.extend(&block.removed - &kept.removed);
        }
    }
    result
}

/// `lines` as one consecutive run, or `None` when it has a gap.
fn line_run(lines: impl Iterator<Item = usize>) -> Option<RangeInclusive<usize>> {
    let lines = lines.collect::<Vec<_>>();
    let (first, last) = (*lines.iter().min()?, *lines.iter().max()?);
    (last - first + 1 == lines.len()).then_some(first..=last)
}

/// The statements of a block, paired by position when both sides hold the
/// same number, else the whole block as one pair.
fn paired(new: Vec<Vec<Token>>, old: Vec<Vec<Token>>) -> Vec<(Vec<Token>, Vec<Token>)> {
    if new.len() == old.len() {
        return new.into_iter().zip(old).collect();
    }
    vec![(
        new.into_iter().flatten().collect(),
        old.into_iter().flatten().collect(),
    )]
}

/// The new-side and old-side lines of one statement pair that hold a changed
/// token. `None` when the edit seeds no probe itself, so nothing around it may
/// be left out: it sits in an attribute or a `use`, or only on `} else {` or
/// closers.
fn edited_lines(
    new_side: &Side<'_>,
    new: &[Token],
    old: &[Token],
) -> Option<(BTreeSet<usize>, BTreeSet<usize>)> {
    let same = |a: &Token, b: &Token| a.kind == b.kind && a.text == b.text;
    let shared_start = new
        .iter()
        .zip(old)
        .take_while(|(new, old)| same(new, old))
        .count();
    let limit = new.len().min(old.len()) - shared_start;
    let shared_end = new
        .iter()
        .rev()
        .zip(old.iter().rev())
        .take(limit)
        .take_while(|(new, old)| same(new, old))
        .count();
    let mut new_edit = shared_start..new.len() - shared_end;
    let mut old_edit = shared_start..old.len() - shared_end;
    let (kept_new, kept_old);
    let inert = |tokens: &[Token]| tokens.iter().any(|token| token.inert);
    if inert(&new[new_edit.clone()]) || inert(&old[old_edit.clone()]) {
        return None;
    }
    match (new_edit.is_empty(), old_edit.is_empty()) {
        // The same tokens: a pure rewrap (trailing commas included).
        (true, true) => return Some(Default::default()),
        (false, true) => {
            new_edit = on_fewest_lines(new, new_edit);
            kept_new = all_lines(&new[new_edit]);
            kept_old = BTreeSet::new();
        }
        (true, false) => {
            old_edit = on_fewest_lines(old, old_edit);
            kept_old = all_lines(&old[old_edit.clone()]);
            // Tokens before the deletion are shared from the start, so the
            // deletion's start is also the new side's cut.
            kept_new = new
                .get(old_edit.start)
                .or(new.last())
                .map(|token| token.lines.clone().collect())
                .unwrap_or_default();
        }
        (false, false) => {
            kept_new = all_lines(&new[new_edit]);
            kept_old = all_lines(&old[old_edit]);
        }
    }
    if !kept_new
        .iter()
        .any(|&line| new_side.line(line).is_some_and(seeds_a_probe))
    {
        return None;
    }
    let arm_heads = new
        .iter()
        .filter(|token| token.lines.clone().any(|line| kept_new.contains(&line)))
        .filter_map(|token| token.arm_head)
        .collect::<BTreeSet<_>>();
    Some((&kept_new | &arm_heads, kept_old))
}

/// Whether the seeding loop reads `text` as more than structure: not a line
/// of closers, not `} else {`, and not one it skips (an attribute, a comment,
/// an import).
fn seeds_a_probe(text: &str) -> bool {
    let text = text.trim();
    super::diff::names_an_edit(text)
        && !super::classify::is_structural_delimiter_line(text)
        && !super::classify::should_ignore_changed_line(text)
}

fn all_lines(tokens: &[Token]) -> BTreeSet<usize> {
    tokens
        .iter()
        .flat_map(|token| token.lines.clone())
        .collect()
}

/// An insertion into (or deletion from) otherwise equal tokens can be read
/// at several places when the tokens around it repeat: `.b().c()` holds the
/// added `.b()` or the added `b().`. Of those equal readings, the one that
/// touches the fewest lines, and among them the first.
fn on_fewest_lines(tokens: &[Token], edit: Range<usize>) -> Range<usize> {
    let same =
        |a: usize, b: usize| tokens[a].kind == tokens[b].kind && tokens[a].text == tokens[b].text;
    // Tokens are in source order, so a window spans the lines from its first
    // token to its last; reading only those keeps a long run of equal tokens
    // linear.
    let span = |edit: &Range<usize>| {
        let last = &tokens[edit.end - 1].lines;
        last.end() - tokens[edit.start].lines.start()
    };
    let mut candidate = edit.clone();
    let mut best = edit;
    while candidate.start > 0 && same(candidate.start - 1, candidate.end - 1) {
        candidate = candidate.start - 1..candidate.end - 1;
        if span(&candidate) <= span(&best) {
            best = candidate.clone();
        }
    }
    best
}

/// One code token: its kind and text, the 1-based lines it spans, and
/// whether it belongs to an attribute or a `use`, which seed no probe.
#[derive(Clone, Debug)]
struct Token {
    kind: SyntaxKind,
    text: String,
    lines: RangeInclusive<usize>,
    inert: bool,
    /// The line of the `=>` whose arm body holds this token, when that body
    /// starts on a later line.
    arm_head: Option<usize>,
}

struct Side<'a> {
    source: &'a str,
    root: SyntaxNode,
    /// Byte offset where each 1-based line starts (`starts[0]` is line 1).
    starts: Vec<usize>,
}

impl<'a> Side<'a> {
    fn of(source: &'a str) -> Option<Self> {
        let root = parse_clean_source_file(source)?.tree().syntax().clone();
        let mut starts = vec![0];
        starts.extend(source.match_indices('\n').map(|(at, _)| at + 1));
        Some(Self {
            source,
            root,
            starts,
        })
    }

    fn line(&self, line: usize) -> Option<&'a str> {
        let start = *self.starts.get(line.checked_sub(1)?)?;
        let end = self.starts.get(line).copied().unwrap_or(self.source.len());
        self.source.get(start..end)
    }

    fn line_at(&self, offset: usize) -> usize {
        self.starts.partition_point(|start| *start <= offset)
    }

    /// The code tokens on `lines`, split into whole statements when `lines`
    /// holds only whole statements of one body, else as one segment. `None`
    /// when the lines are not inside a function body or a token crosses
    /// their edge.
    fn segments(&self, lines: &RangeInclusive<usize>) -> Option<Vec<Vec<Token>>> {
        let start = *self.starts.get(lines.start().checked_sub(1)?)?;
        let end = self
            .starts
            .get(*lines.end())
            .copied()
            .unwrap_or(self.source.len());
        let tokens = self.code_tokens(start..end)?;
        let (first, last) = (tokens.first()?, tokens.last()?);
        let range = first.text_range().cover(last.text_range());
        let covering = match self.root.covering_element(range) {
            NodeOrToken::Node(node) => node,
            NodeOrToken::Token(token) => token.parent()?,
        };
        let body = covering
            .ancestors()
            .find(|node| node.kind() == SyntaxKind::STMT_LIST)?;
        let statements = body
            .children()
            .filter(|node| {
                node.text_range()
                    .intersect(range)
                    .is_some_and(|r| !r.is_empty())
            })
            .collect::<Vec<_>>();
        // Attributes and trailing comments belong to a statement node but
        // not to its code, so the edges compare code tokens.
        let whole = !statements.is_empty()
            && tokens.iter().all(|token| {
                statements
                    .iter()
                    .any(|node| node.text_range().contains_range(token.text_range()))
            })
            && statements.iter().all(|node| {
                let range = node.text_range();
                code_start(node).is_some_and(|at| at >= start) && usize::from(range.end()) <= end
            });
        if !whole {
            return Some(vec![self.read(&tokens)]);
        }
        Some(
            statements
                .iter()
                .map(|node| {
                    let own = tokens
                        .iter()
                        .filter(|token| node.text_range().contains_range(token.text_range()))
                        .cloned()
                        .collect::<Vec<_>>();
                    self.read(&own)
                })
                .collect(),
        )
    }

    /// Non-trivia tokens inside `range`; `None` when one crosses its edge
    /// (a multi-line string literal that starts or ends elsewhere).
    fn code_tokens(&self, range: Range<usize>) -> Option<Vec<SyntaxToken>> {
        let mut out = Vec::new();
        let offset = ra_ap_syntax::TextSize::try_from(range.start).ok()?;
        let mut next = self.root.token_at_offset(offset).right_biased();
        while let Some(token) = next {
            let at = usize::from(token.text_range().start());
            if at >= range.end {
                break;
            }
            if !token.kind().is_trivia() {
                if at < range.start || usize::from(token.text_range().end()) > range.end {
                    return None;
                }
                out.push(token.clone());
            }
            next = token.next_token();
        }
        Some(out)
    }

    /// `tokens` with their lines, without a trailing comma rustfmt adds when
    /// it wraps a list. A one-element tuple's comma is its type, and a macro
    /// can match one, so both stay.
    fn read(&self, tokens: &[SyntaxToken]) -> Vec<Token> {
        tokens
            .iter()
            .filter(|token| !is_optional_trailing_comma(token))
            .map(|token| {
                let range = token.text_range();
                let first = self.line_at(usize::from(range.start()));
                let last = self.line_at(usize::from(range.end()).saturating_sub(1));
                Token {
                    kind: token.kind(),
                    text: token.text().to_string(),
                    lines: first..=last.max(first),
                    inert: token
                        .parent_ancestors()
                        .any(|node| matches!(node.kind(), SyntaxKind::ATTR | SyntaxKind::USE)),
                    arm_head: self.arm_head(token),
                }
            })
            .collect()
    }

    /// See [`Token::arm_head`]; the innermost arm around `token` decides.
    fn arm_head(&self, token: &SyntaxToken) -> Option<usize> {
        let arm = token.parent_ancestors().find_map(ast::MatchArm::cast)?;
        let body = arm.expr()?.syntax().text_range();
        let head = self.line_at(usize::from(arm.fat_arrow_token()?.text_range().start()));
        (body.contains_range(token.text_range()) && head < self.line_at(usize::from(body.start())))
            .then_some(head)
    }
}

fn code_start(node: &SyntaxNode) -> Option<usize> {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .find(|token| !token.kind().is_trivia())
        .map(|token| usize::from(token.text_range().start()))
}

fn is_optional_trailing_comma(token: &SyntaxToken) -> bool {
    if token.kind() != SyntaxKind::COMMA {
        return false;
    }
    let mut next = token.next_token();
    while let Some(trivia) = next.as_ref().filter(|token| token.kind().is_trivia()) {
        next = trivia.next_token();
    }
    next.is_some_and(|next| {
        matches!(
            next.kind(),
            SyntaxKind::R_PAREN | SyntaxKind::R_BRACK | SyntaxKind::R_CURLY
        )
    }) && token.parent().is_some_and(|parent| {
        !matches!(
            parent.kind(),
            SyntaxKind::TUPLE_EXPR
                | SyntaxKind::TUPLE_PAT
                | SyntaxKind::TUPLE_TYPE
                | SyntaxKind::TOKEN_TREE
        )
    })
}

#[cfg(test)]
mod tests;
