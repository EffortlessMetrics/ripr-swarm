//! #21814: the condition a changed comparison replaced, read from the diff.
//!
//! `ripr check` knows both sides of the change; the stub producer sees only
//! the new source. This module names the old side in the form
//! `ripr agent stub --was` takes: the old comparison, or `false`/`true` when
//! the condition was added.
//!
//! The diff and the new file give back the old file exactly, so the old side
//! is proved, not guessed: undoing one edit of the condition in the new
//! function has to give the old function, token for token. An input chosen
//! from the two conditions then tells the two functions apart unless both
//! branches give the same result. A second edit in the function (swapped
//! branches, a removed `let`, a clamp turned into a guard) or a changed
//! constant leaves the old side [`OldSide::Unknown`], and the caller shows no
//! input value.

use super::super::facts::rust_source_text;
use super::super::seams::{RepoSeam, SeamKind};
use super::super::syntax::parse_clean_source_file;
use super::one_line;
use super::separating::parse_condition;
use crate::analysis_outcome::ChangedLineIndex;
use ra_ap_syntax::ast::{self, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxKind, SyntaxNode, TextRange, TextSize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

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

/// The change one finding reports, as far as it names the old condition.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConditionChange<'a> {
    pub(crate) root: &'a Path,
    /// The changed constant and its old declaration, when the finding is
    /// about that declaration.
    pub(crate) constant: Option<(&'a str, &'a str)>,
    /// `None` when the diff is not at hand.
    pub(crate) diff: Option<&'a ChangedLineIndex>,
}

/// The old side of `seam` for one finding's change.
pub(crate) fn old_side(change: ConditionChange<'_>, seam: &RepoSeam, source: &str) -> OldSide {
    if seam.kind() != SeamKind::PredicateBoundary {
        return OldSide::NoOldCode;
    }
    read(change, seam, source).unwrap_or(OldSide::Unknown)
}

fn read(change: ConditionChange<'_>, seam: &RepoSeam, source: &str) -> Option<OldSide> {
    let diff = change.diff?;
    // Predicate seams are measured in this normalized text.
    let source = rust_source_text(source.as_bytes());
    let new = parse_clean_source_file(source.text.as_ref())?.tree();
    let path = index_path(change.root, seam.file());
    let old_text = match diff.lines_of(&path) {
        Some(added) => old_file(source.text.as_ref(), added, diff.removed_lines_of(&path)),
        None => source.text.to_string(),
    };
    let old = parse_clean_source_file(&old_text)?.tree();
    let target = target(&new, seam)?;
    let owner = target.ancestors().find_map(ast::Fn::cast)?;
    let place = place_of(&owner)?;
    let [_] = functions_at(&new, &place).as_slice() else {
        return None;
    };
    let before = functions_at(&old, &place);
    let before = match before.as_slice() {
        [] => {
            let name = owner.name()?.text().to_string();
            return is_new_function(&name, &new, &old, diff).then_some(OldSide::NoOldCode);
        }
        [before] => before,
        _ => return None,
    };
    let edit = Edit {
        new: tokens(owner.syntax()),
        old: tokens(before.syntax()),
    };
    let was = match change.constant {
        // Only the constant changed; the function reads as it did.
        Some((name, declaration)) => edit
            .without(&[], None)
            .then(|| with_old_constant(seam, name, declaration))??,
        None => match edit.replaced(&target, before.syntax()) {
            Some(was) => was,
            None => edit
                .added(&target, diff.lines_of(&path)?, source.text.as_ref())?
                .to_string(),
        },
    };
    let changed = change.constant.map(|(name, _)| name);
    let words = identifiers(&target.text().to_string())
        .chain(identifiers(&was))
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    words
        .iter()
        .filter(|word| Some(word.as_str()) != changed)
        .all(|word| same_constant(word, &new, &old, diff))
        .then_some(OldSide::Was(was))
}

/// `file` as the index spells it: root-relative, from normal components.
fn index_path(root: &Path, file: &Path) -> String {
    let relative = file
        .strip_prefix(root)
        .unwrap_or(file)
        .components()
        .filter(|component| matches!(component, Component::Normal(_)))
        .collect::<PathBuf>();
    crate::analysis::stable_path_text(&relative)
}

/// The file before the change: the new file without its added lines and with
/// each removed line back at its place.
fn old_file(new: &str, added: &BTreeSet<usize>, removed: &[(usize, String)]) -> String {
    let mut back = BTreeMap::<usize, Vec<&str>>::new();
    for (line, text) in removed {
        back.entry(*line).or_default().push(text);
    }
    let mut old = Vec::new();
    for (index, text) in new.lines().enumerate() {
        old.extend(back.remove(&(index + 1)).unwrap_or_default());
        if !added.contains(&(index + 1)) {
            old.push(text);
        }
    }
    old.extend(back.into_values().flatten());
    let mut old = old.join("\n");
    old.push('\n');
    old
}

/// The seam's condition in the new file.
fn target(new: &SourceFile, seam: &RepoSeam) -> Option<SyntaxNode> {
    let offset = TextSize::try_from(seam.byte_offset()).ok()?;
    let text = squash(seam_condition(seam)?.syntax());
    new.syntax()
        .descendants()
        .filter(|node| {
            node.text_range().contains_inclusive(offset)
                && ast::Expr::can_cast(node.kind())
                && squash(node) == text
        })
        .min_by_key(|node| node.text_range().len())
}

/// The seam's expression, which may be the head of an `if`.
fn seam_condition(seam: &RepoSeam) -> Option<ast::Expr> {
    let text = seam.expression().trim();
    parse_condition(text.strip_prefix("if ").unwrap_or(text)).map(unwrapped)
}

/// Where a function sits: the heads of the items around it, then its name.
fn place_of(function: &ast::Fn) -> Option<Vec<String>> {
    let mut place = vec![function.name()?.text().to_string()];
    for node in function.syntax().ancestors().skip(1) {
        let named = |name: Option<ast::Name>| name.map(|name| name.text().to_string());
        if let Some(item) = ast::Impl::cast(node.clone()) {
            let body = item.assoc_item_list()?.syntax().text_range();
            place.push(
                tokens(item.syntax())
                    .into_iter()
                    .filter(|token| !body.contains_range(token.range))
                    .map(|token| token.text)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        } else if let Some(item) = ast::Module::cast(node.clone()) {
            place.push(named(item.name())?);
        } else if let Some(item) = ast::Trait::cast(node.clone()) {
            place.push(named(item.name())?);
        } else if let Some(item) = ast::Fn::cast(node) {
            place.push(named(item.name())?);
        }
    }
    Some(place)
}

fn functions_at(file: &SourceFile, place: &[String]) -> Vec<ast::Fn> {
    file.syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| place_of(function).as_deref() == Some(place))
        .collect()
}

/// Whether the function `name` has no old form: no Rust file in the diff lost
/// a function of that name, and this file lost none it could have been
/// renamed from.
fn is_new_function(
    name: &str,
    new: &SourceFile,
    old: &SourceFile,
    diff: &ChangedLineIndex,
) -> bool {
    let names = |file: &SourceFile| {
        file.syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter_map(|function| Some(function.name()?.text().to_string()))
            .collect::<BTreeSet<_>>()
    };
    names(old).is_subset(&names(new)) && !removes(diff, &["fn"], name)
}

/// Whether a removed line declares `name` after one of `keywords`.
fn removes(diff: &ChangedLineIndex, keywords: &[&str], name: &str) -> bool {
    diff.removed_lines().any(|(_, text)| {
        let words = identifiers(text).collect::<Vec<_>>();
        words
            .windows(2)
            .any(|pair| keywords.contains(&pair[0]) && pair[1] == name)
    })
}

/// Whether `name` means the same constant before and after the change. True
/// for a name that is no constant.
fn same_constant(name: &str, new: &SourceFile, old: &SourceFile, diff: &ChangedLineIndex) -> bool {
    let declared = |file: &SourceFile| {
        file.syntax()
            .descendants()
            .filter(|node| ast::Const::can_cast(node.kind()) || ast::Static::can_cast(node.kind()))
            .filter(|node| {
                node.children()
                    .find_map(ast::Name::cast)
                    .is_some_and(|declared| declared.text() == name)
            })
            .map(|node| squash(&node))
            .collect::<Vec<_>>()
    };
    declared(new) == declared(old) && !removes(diff, &["const", "static", "mut"], name)
}

fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
}

struct Token {
    text: String,
    range: TextRange,
}

fn tokens(node: &SyntaxNode) -> Vec<Token> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
        .map(|token| Token {
            text: token.text().to_string(),
            range: token.text_range(),
        })
        .collect()
}

/// The new and the old function as tokens.
struct Edit {
    new: Vec<Token>,
    old: Vec<Token>,
}

impl Edit {
    /// Whether the new function without the code in `dropped`, except the
    /// part in `kept`, is the old one.
    fn without(&self, dropped: &[TextRange], kept: Option<TextRange>) -> bool {
        self.new
            .iter()
            .filter(|token| {
                !dropped
                    .iter()
                    .any(|range| range.contains_range(token.range))
                    || kept.is_some_and(|range| range.contains_range(token.range))
            })
            .map(|token| &token.text)
            .eq(self.old.iter().map(|token| &token.text))
    }

    /// The old condition in `target`'s place, when it is all that changed.
    fn replaced(&self, target: &SyntaxNode, old: &SyntaxNode) -> Option<String> {
        let range = target.text_range();
        let start = self
            .new
            .iter()
            .position(|token| range.contains_range(token.range))?;
        let end = self
            .new
            .iter()
            .rposition(|token| range.contains_range(token.range))?
            + 1;
        let after = self.new.len() - end;
        let until = self.old.len().checked_sub(after)?;
        let same = |new: &[Token], old: &[Token]| {
            new.iter()
                .map(|token| &token.text)
                .eq(old.iter().map(|token| &token.text))
        };
        let place = self.old.get(start..until)?;
        if !same(&self.new[..start], &self.old[..start])
            || !same(&self.new[end..], &self.old[until..])
            || same(&self.new[start..end], place)
        {
            return None;
        }
        let range = TextRange::new(place.first()?.range.start(), place.last()?.range.end());
        let was = old
            .descendants()
            .find(|node| node.text_range() == range && ast::Expr::can_cast(node.kind()))
            .and_then(ast::Expr::cast)
            .map(unwrapped)?;
        // Code the change put behind the condition is no old condition.
        let block = matches!(
            was,
            ast::Expr::IfExpr(_)
                | ast::Expr::MatchExpr(_)
                | ast::Expr::BlockExpr(_)
                | ast::Expr::MacroExpr(_)
        );
        (!block).then(|| was_text(&was.syntax().text().to_string()))?
    }

    /// The constant an added condition stands in for: what it would have to
    /// be for the new function to do what the old one did.
    fn added(&self, target: &SyntaxNode, added: &BTreeSet<usize>, source: &str) -> Option<bool> {
        let mut negated = false;
        let mut child = target.clone();
        let was = loop {
            let parent = child.parent()?;
            if let Some(prefix) = ast::PrefixExpr::cast(parent.clone()) {
                if prefix.op_kind()? != ast::UnaryOp::Not {
                    return None;
                }
                negated = !negated;
            } else if let Some(binary) = ast::BinExpr::cast(parent.clone()) {
                let ast::BinaryOp::LogicOp(op) = binary.op_kind()? else {
                    return None;
                };
                let other = [binary.lhs()?, binary.rhs()?]
                    .into_iter()
                    .find(|side| *side.syntax() != child)?;
                if self.without(&[parent.text_range()], Some(other.syntax().text_range())) {
                    break op == ast::LogicOp::And;
                }
            } else if let Some(branch) = ast::IfExpr::cast(parent.clone()) {
                if *branch.condition()?.syntax() != child {
                    return None;
                }
                break self.added_branch(&branch, added, source)?;
            } else if ast::MatchGuard::can_cast(parent.kind()) {
                let arm = parent.parent()?;
                if self.without(&[parent.text_range()], None) {
                    break true;
                }
                if self.without(&[arm.text_range()], None) {
                    break false;
                }
                return None;
            } else if !ast::ParenExpr::can_cast(parent.kind()) {
                return None;
            }
            child = parent;
        };
        Some(was != negated)
    }

    /// Which branch of an added `if` the old function took: `true` for the
    /// one its condition guards.
    fn added_branch(
        &self,
        branch: &ast::IfExpr,
        added: &BTreeSet<usize>,
        source: &str,
    ) -> Option<bool> {
        let range = branch.syntax().text_range();
        let ran = |block: &ast::BlockExpr| {
            let inner = block.stmt_list().and_then(|list| {
                Some(TextRange::new(
                    list.l_curly_token()?.text_range().end(),
                    list.r_curly_token()?.text_range().start(),
                ))
            });
            self.without(&[range], Some(block.syntax().text_range()))
                || inner
                    .is_some_and(|inner| !inner.is_empty() && self.without(&[range], Some(inner)))
        };
        let then = ran(&branch.then_branch()?);
        let otherwise = match branch.else_branch() {
            Some(ast::ElseBranch::Block(block)) => ran(&block),
            Some(ast::ElseBranch::IfExpr(next)) => {
                self.without(&[range], Some(next.syntax().text_range()))
            }
            None => false,
        };
        match (then, otherwise) {
            (true, true) => return None,
            (false, false) => {}
            (then, _) => return Some(then),
        }
        // Neither branch is old code: the whole chain is new. Guards added
        // beside it are left out as well.
        let mut chain = branch.syntax().clone();
        loop {
            let from_else = chain
                .parent()
                .and_then(ast::IfExpr::cast)
                .and_then(|outer| {
                    let start = outer.else_token()?.text_range().start();
                    Some((outer, TextRange::new(start, chain.text_range().end())))
                });
            let Some((outer, tail)) = from_else else {
                break;
            };
            if self.without(&[tail], None) {
                return Some(false);
            }
            chain = outer.syntax().clone();
        }
        let statement = |node: SyntaxNode| {
            node.parent()
                .filter(|parent| ast::ExprStmt::can_cast(parent.kind()))
                .unwrap_or(node)
        };
        let chain = statement(chain);
        let mut dropped = vec![chain.text_range()];
        if self.without(&dropped, None) {
            return Some(false);
        }
        let line = |at: TextSize| {
            source
                .get(..usize::from(at))
                .map_or(1, |head| head.matches('\n').count() + 1)
        };
        dropped.extend(
            chain
                .siblings(ra_ap_syntax::Direction::Next)
                .chain(chain.siblings(ra_ap_syntax::Direction::Prev))
                .filter(|node| {
                    let guard = match ast::ExprStmt::cast(node.clone()) {
                        Some(statement) => statement.expr(),
                        None => ast::Expr::cast(node.clone()),
                    };
                    let range = node.text_range();
                    matches!(guard, Some(ast::Expr::IfExpr(_)))
                        && (line(range.start())..=line(range.end())).all(|at| added.contains(&at))
                })
                .map(|node| node.text_range()),
        );
        self.without(&dropped, None).then_some(false)
    }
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
    let condition = seam_condition(seam)?;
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

fn unwrapped(mut expr: ast::Expr) -> ast::Expr {
    while let ast::Expr::ParenExpr(paren) = &expr {
        match paren.expr() {
            Some(inner) => expr = inner,
            None => break,
        }
    }
    expr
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
