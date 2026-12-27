//! #22053, #22051 (RIPR-SPEC-0001): an added line that holds nothing but the
//! opening of a container whose contents carry their own probes.
//!
//! - The header of an inherent `impl` block the diff adds (`impl V {`). It
//!   runs nothing, and each item in the block is probed on its own lines.
//! - The opening line of a `match` in a function the diff adds, when the
//!   `match` is a statement or the last value of a block and its scrutinee
//!   only names a value (`match self {`, `match self.kind {`). Each arm is
//!   probed, and an arm no test selects says so itself.
//!
//! Both are read from a clean parse of the new source, after every probe is
//! seeded, because the rule depends on the contents being reported: each item
//! must hold an added-side probe, and each arm one about that arm: a probe in
//! its body (`4 => return x,`) says nothing about choosing it. No two may share
//! a line, or one would speak for the other.
//! These keep their probe:
//!
//! - `impl Trait for V {`, which can change which code an unchanged call runs;
//! - a block or function that holds an unchanged line, so existing code was
//!   wrapped or edited;
//! - a `match` in a function whose name the old file already declares, or
//!   whose arms it already spells. Git can match an edited function's old text
//!   with a copy beside it, and the edited one then reads as wholly added;
//! - a `match` that shares its line or its value with something else
//!   (`total += match k {`, `let x = match k {`, `0 => match k {`,
//!   `match k { .. }?`): the probe on that line can be the only one the rest
//!   of the line has;
//! - a scrutinee or an `impl` type that computes something
//!   (`match self.size / 2 {`, `match *wrapper {`, `impl Buffer<{ 2 * 3 }> {`),
//!   and a line with an old text.

use super::SeededProbe;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::ProbeFamily;
use ra_ap_syntax::ast::{HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// One opening line and, for each of its contents, the 1-based lines that must
/// hold a probe.
struct Opener {
    lines: RangeInclusive<usize>,
    /// The opening text without its brace or any whitespace.
    text: String,
    contents: Vec<RangeInclusive<usize>>,
    /// Only a probe about a match arm speaks for these contents.
    arms: bool,
}

/// Drops the probes of opening lines whose contents all keep a probe.
pub(super) fn drop_opening_line_probes(
    changed: &ChangedFile,
    source: &str,
    probes: &mut Vec<SeededProbe>,
) {
    let opens_container = |seeded: &SeededProbe| {
        let text = seeded.probe.expression.trim_start();
        ["impl", "unsafe impl", "match"].iter().any(|keyword| {
            text.strip_prefix(keyword)
                .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
    };
    if !probes.iter().any(opens_container) {
        return;
    }
    let (Some(parse), Some(old_source)) = (
        parse_clean_source_file(source),
        reconstruct_old_source(source, changed),
    ) else {
        return;
    };
    let Some(old_parse) = parse_clean_source_file(&old_source) else {
        return;
    };
    let file = Source::new(
        changed,
        source,
        declared_functions(old_parse.tree().syntax()),
        without_whitespace(&old_source),
    );
    let openers = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(|node| {
            if let Some(item) = ast::Impl::cast(node.clone()) {
                file.added_impl(&item)
            } else {
                file.added_match(&ast::MatchExpr::cast(node)?)
            }
        })
        .collect::<Vec<_>>();
    let opened_by = |seeded: &SeededProbe| {
        let probe = &seeded.probe;
        let old_text = probe.before.is_some() || probe.after.is_none();
        openers
            .iter()
            .filter(|_| !old_text && opens_container(seeded))
            .find(|opener| {
                opener.lines.contains(&probe.location.line)
                    && opener.covers(&probe.expression, &probe.family)
            })
    };
    // An arm that holds nothing but the probe of another opening line
    // (`0 => match b {`) has none about itself.
    let lines_with = |arms_only: bool| {
        probes
            .iter()
            .filter(|seeded| seeded.probe.after.is_some() && !opens_container(seeded))
            .filter(|seeded| !arms_only || seeded.probe.family == ProbeFamily::MatchArm)
            .map(|seeded| seeded.probe.location.line)
            .collect::<BTreeSet<_>>()
    };
    let (probed, probed_arms) = (lines_with(false), lines_with(true));
    let keep = probes
        .iter()
        .map(|seeded| {
            opened_by(seeded).is_none_or(|opener| {
                let speaking = if opener.arms { &probed_arms } else { &probed };
                opener.contents.is_empty()
                    || opener
                        .contents
                        .iter()
                        .any(|lines| speaking.range(lines.clone()).next().is_none())
            })
        })
        .collect::<Vec<_>>();
    let mut keep = keep.into_iter();
    probes.retain(|_| keep.next().unwrap_or(true));
}

impl Opener {
    /// Whether a probe is about the opening text and nothing after it. A
    /// header wrapped over several lines is probed line by line.
    fn covers(&self, expression: &str, family: &ProbeFamily) -> bool {
        let opening = without_whitespace(expression);
        let opening = opening.strip_suffix('{').unwrap_or(&opening);
        match family {
            ProbeFamily::MatchArm => self.text == opening,
            ProbeFamily::StaticUnknown => self.text.starts_with(opening),
            _ => false,
        }
    }
}

fn without_whitespace(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The name after every `fn` keyword under `root`, macro bodies included.
fn declared_functions(root: &SyntaxNode) -> BTreeSet<String> {
    let mut tokens = root
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia());
    let mut names = BTreeSet::new();
    while let Some(token) = tokens.next() {
        if token.kind() == SyntaxKind::FN_KW
            && let Some(name) = tokens.next()
        {
            names.insert(unraw(name.text()).to_string());
        }
    }
    names
}

/// `r#type` and `type` name the same item.
fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

struct Source<'a> {
    text: &'a str,
    /// Every function name the old file declares.
    old_functions: BTreeSet<String>,
    /// The old file without any whitespace.
    old_text: String,
    line_starts: Vec<usize>,
    added: BTreeSet<usize>,
}

impl<'a> Source<'a> {
    fn new(
        changed: &ChangedFile,
        text: &'a str,
        old_functions: BTreeSet<String>,
        old_text: String,
    ) -> Self {
        Self {
            text,
            old_functions,
            old_text,
            line_starts: std::iter::once(0)
                .chain(text.match_indices('\n').map(|(at, _)| at + 1))
                .collect(),
            added: changed
                .added_lines
                .iter()
                .map(|line| line.new_side_line)
                .collect(),
        }
    }

    fn line_of(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|start| *start <= offset)
    }

    fn lines(&self, node: &SyntaxNode) -> RangeInclusive<usize> {
        let start = node
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .find(|token| !token.kind().is_trivia())
            .map_or(node.text_range().start(), |token| {
                token.text_range().start()
            });
        self.line_of(start.into())
            ..=self.line_of(usize::from(node.text_range().end()).saturating_sub(1))
    }

    fn line_text(&self, line: usize) -> &str {
        let start = line.checked_sub(1).and_then(|at| self.line_starts.get(at));
        let end = self
            .line_starts
            .get(line)
            .copied()
            .unwrap_or(self.text.len());
        start
            .and_then(|start| self.text.get(*start..end))
            .unwrap_or_default()
            .trim()
    }

    /// Every line of `node` is added. A blank line or a lone closer may read
    /// as unchanged, because Git can match those with any other.
    fn is_added(&self, node: &SyntaxNode) -> bool {
        self.lines(node).all(|line| {
            self.added.contains(&line)
                || self
                    .line_text(line)
                    .chars()
                    .all(|c| matches!(c, '}' | ')' | ']' | ';' | ','))
        })
    }

    /// The lines from the byte `from` through the opening brace of `body`, when
    /// they hold nothing else and each of `contents` has lines of its own.
    /// `contents` pairs the whole lines of an item with the lines that must
    /// hold its probe.
    fn opening_lines(
        &self,
        from: usize,
        body: &SyntaxNode,
        contents: Vec<(RangeInclusive<usize>, RangeInclusive<usize>)>,
    ) -> Option<Opener> {
        let brace = body
            .children_with_tokens()
            .find(|element| element.kind() == SyntaxKind::L_CURLY)?;
        let (first, last) = (
            self.line_of(from),
            self.line_of(brace.text_range().start().into()),
        );
        let opening = self.text.get(from..brace.text_range().start().into())?;
        let line_start = *self.line_starts.get(first.checked_sub(1)?)?;
        let starts_line = self.text.get(line_start..from)?.trim().is_empty();
        let ends_line = self.line_text(last).ends_with('{');
        let mut above = last;
        let apart = contents.iter().all(|(whole, _)| {
            let below = *whole.start() > above;
            above = *whole.end();
            below
        });
        (starts_line && ends_line && apart).then_some(Opener {
            lines: first..=last,
            text: without_whitespace(opening),
            contents: contents.into_iter().map(|(_, probed)| probed).collect(),
            arms: body.kind() == SyntaxKind::MATCH_ARM_LIST,
        })
    }

    fn added_impl(&self, item: &ast::Impl) -> Option<Opener> {
        // An attribute on the block can be a macro that rewrites it.
        let documented_only = item.attrs().all(|attr| {
            attr.path()
                .is_some_and(|path| path.syntax().text() == "doc")
        });
        if item.trait_().is_some() || !documented_only || !self.is_added(item.syntax()) {
            return None;
        }
        let from = item
            .unsafe_token()
            .or_else(|| item.impl_token())?
            .text_range()
            .start()
            .into();
        let items = item.assoc_item_list()?;
        // `impl Buffer<{ 2 * 3 }> {` computes which type it extends.
        let computes = item
            .syntax()
            .children()
            .filter(|part| part != items.syntax())
            .flat_map(|part| part.descendants())
            .filter_map(ast::Expr::cast)
            .any(|part| !matches!(part, ast::Expr::Literal(_) | ast::Expr::PathExpr(_)));
        if computes {
            return None;
        }
        // `#![cfg(..)]` inside the braces is on the block too.
        if items
            .syntax()
            .children()
            .any(|child| ast::Attr::can_cast(child.kind()))
        {
            return None;
        }
        let contents = items
            .assoc_items()
            .map(|item| (self.lines(item.syntax()), self.lines(item.syntax())))
            .collect();
        self.opening_lines(from, items.syntax(), contents)
    }

    fn added_match(&self, item: &ast::MatchExpr) -> Option<Opener> {
        // Anywhere else, something around the `match` uses its value.
        let stands_alone = item.syntax().parent().is_some_and(|parent| {
            ast::StmtList::can_cast(parent.kind()) || ast::ExprStmt::can_cast(parent.kind())
        });
        if !stands_alone || !only_names_a_value(&item.expr()?) {
            return None;
        }
        let function = item.syntax().ancestors().find_map(ast::Fn::cast)?;
        let arms = item.match_arm_list()?;
        let name = function.name()?;
        let was_there = self.old_functions.contains(unraw(name.text()))
            || self
                .old_text
                .contains(&without_whitespace(&arms.syntax().text().to_string()));
        if was_there || !self.is_added(function.syntax()) {
            return None;
        }
        let from = item.match_token()?.text_range().start().into();
        let contents = arms
            .arms()
            .map(|arm| Some((self.lines(arm.syntax()), self.lines(arm.pat()?.syntax()))))
            .collect::<Option<_>>()?;
        self.opening_lines(from, arms.syntax(), contents)
    }
}

/// `self`, `kind`, `self.kind.0`, and those behind `&` or parentheses. A path
/// with a type or const argument (`N::<{ 2 + 1 }>::V`) can compute, and so can
/// `*wrapper`, through its type's `Deref`; `*self` reads a reference.
fn only_names_a_value(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::PathExpr(path) => !path.syntax().descendants().any(|node| {
            ast::GenericArgList::can_cast(node.kind()) || ast::TypeAnchor::can_cast(node.kind())
        }),
        ast::Expr::FieldExpr(field) => field.expr().is_some_and(|base| only_names_a_value(&base)),
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| only_names_a_value(&inner)),
        ast::Expr::RefExpr(inner) => inner.expr().is_some_and(|inner| only_names_a_value(&inner)),
        ast::Expr::PrefixExpr(inner) => {
            inner.op_kind() == Some(ast::UnaryOp::Deref)
                && inner
                    .expr()
                    .is_some_and(|inner| inner.syntax().text() == "self")
        }
        _ => false,
    }
}
