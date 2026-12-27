//! #22053, #22051 (RIPR-SPEC-0001): an added line that only opens a container
//! whose contents carry their own probes.
//!
//! - The header of an inherent `impl` block the diff adds (`impl V {`). It
//!   runs nothing, and each item in the block is probed on its own lines.
//! - The opening line of a `match` in a function the diff adds, when the
//!   scrutinee only names a value (`match self {`, `match self.kind {`). Each
//!   arm is probed, and an arm no test selects says so itself.
//!
//! Both are read from a clean parse of the new source, after every probe is
//! seeded, because the rule depends on the contents being reported: each item
//! or arm must hold a probe that stays. These keep their probe:
//!
//! - `impl Trait for V {`, which can change which code an unchanged call runs;
//! - a block or function that holds an unchanged line, so existing code was
//!   wrapped or edited, and a function whose name a removed line also
//!   declares, since a moved function can be edited on the way;
//! - a scrutinee that computes something (`match self.size / 2 {`), a line
//!   with an old text, and a line that holds anything else.

use super::SeededProbe;
use crate::analysis::diff::ChangedFile;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::{HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast};
use std::collections::BTreeSet;

/// One opening line and the 1-based line ranges its contents fill.
struct Opener {
    lines: std::ops::RangeInclusive<usize>,
    contents: Vec<std::ops::RangeInclusive<usize>>,
}

/// Drops the probes of opening lines whose contents all keep a probe.
pub(super) fn drop_container_line_probes(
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
    let Some(parse) = parse_clean_source_file(source) else {
        return;
    };
    let file = Source::new(changed, source);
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
            .find(|opener| opener.lines.contains(&probe.location.line))
    };
    // Contents count only the probes that stay, so an arm that holds nothing
    // but another opening line does not vouch for its own.
    let staying = probes
        .iter()
        .filter(|seeded| opened_by(seeded).is_none())
        .map(|seeded| seeded.probe.location.line)
        .collect::<BTreeSet<_>>();
    let keep = probes
        .iter()
        .map(|seeded| {
            opened_by(seeded).is_none_or(|opener| {
                opener.contents.is_empty()
                    || opener
                        .contents
                        .iter()
                        .any(|lines| staying.range(lines.clone()).next().is_none())
            })
        })
        .collect::<Vec<_>>();
    let mut keep = keep.into_iter();
    probes.retain(|_| keep.next().unwrap_or(true));
}

struct Source<'a> {
    changed: &'a ChangedFile,
    text: &'a str,
    line_starts: Vec<usize>,
    added: BTreeSet<usize>,
}

impl<'a> Source<'a> {
    fn new(changed: &'a ChangedFile, text: &'a str) -> Self {
        Self {
            changed,
            text,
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

    fn lines(&self, node: &SyntaxNode) -> std::ops::RangeInclusive<usize> {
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

    /// The lines from `from` through the opening brace of `body`, when the
    /// brace ends its line and the contents start below it.
    fn opening_lines(
        &self,
        from: usize,
        body: &SyntaxNode,
        contents: Vec<std::ops::RangeInclusive<usize>>,
    ) -> Option<Opener> {
        let brace = body
            .children_with_tokens()
            .find(|element| element.kind() == SyntaxKind::L_CURLY)?;
        let last = self.line_of(brace.text_range().start().into());
        let ends_line = self.line_text(last).ends_with('{');
        let below = contents.iter().all(|lines| *lines.start() > last);
        (ends_line && below).then_some(Opener {
            lines: from..=last,
            contents,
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
        let from = self.line_of(item.impl_token()?.text_range().start().into());
        let items = item.assoc_item_list()?;
        let contents = items
            .assoc_items()
            .map(|item| self.lines(item.syntax()))
            .collect();
        self.opening_lines(from, items.syntax(), contents)
    }

    fn added_match(&self, item: &ast::MatchExpr) -> Option<Opener> {
        if !only_names_a_value(&item.expr()?) {
            return None;
        }
        let function = item.syntax().ancestors().find_map(ast::Fn::cast)?;
        let name = function.name()?.text().to_string();
        if !self.is_added(function.syntax()) || self.removes_function(&name) {
            return None;
        }
        let from = self.line_of(item.match_token()?.text_range().start().into());
        let arms = item.match_arm_list()?;
        let contents = arms.arms().map(|arm| self.lines(arm.syntax())).collect();
        self.opening_lines(from, arms.syntax(), contents)
    }

    fn removes_function(&self, name: &str) -> bool {
        self.changed.removed_lines.iter().any(|line| {
            let mut words = line
                .text
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|word| !word.is_empty())
                .skip_while(|word| *word != "fn");
            words.next();
            words.next() == Some(name)
        })
    }
}

/// `self`, `kind`, `self.kind.0`, and those behind `&`, `*` or parentheses.
fn only_names_a_value(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::PathExpr(_) => true,
        ast::Expr::FieldExpr(field) => field.expr().is_some_and(|base| only_names_a_value(&base)),
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| only_names_a_value(&inner)),
        ast::Expr::RefExpr(inner) => inner.expr().is_some_and(|inner| only_names_a_value(&inner)),
        ast::Expr::PrefixExpr(inner) => {
            inner.op_kind() == Some(ast::UnaryOp::Deref)
                && inner.expr().is_some_and(|inner| only_names_a_value(&inner))
        }
        _ => false,
    }
}
