//! #23424: a function whose old and new text mean the same is not changed.
//!
//! `cargo clippy --fix` and `cargo fmt` rewrite a function without changing
//! what it does: `match o { Some(v) => v, None => return 0 }` becomes `let
//! Some(v) = o else { return 0; };`, a last `return x;` becomes `x`,
//! `format!("{}", n)` becomes `format!("{n}")`. Each such line was reported as
//! changed behavior. This module writes both versions of a function in one
//! common form ([`canonical`]) and names the lines whose statements read the
//! same there. Those lines seed no probe.
//!
//! A line is named only when all of this holds:
//!
//! - both files parse without error, and hold one function each of that name,
//!   header and owner (file top level, or the same chain of `mod`, `impl` and
//!   `trait` headers);
//! - the whole body reads the same, or the statement on the line does and so
//!   do the statements it is paired with by position;
//! - nothing else stands on the line: no statement that differs, of any
//!   function, and no code outside the compared functions;
//! - it is in no macro that can read its own tokens or its position in the file
//!   (`line!()`, `stringify!`, a project's own macro).
//!
//! The rewrites are those whose two forms mean the same whatever the types
//! are. `v = v + 2` and `v += 2`, or `len() == 0` and `is_empty()`, call
//! different functions and keep their probes.

mod canonical;
mod format_arguments;

use crate::analysis::diff::ChangedFile;
use crate::analysis::syntax::{parse_clean_source_file_memoized, ra::LineIndex};
use canonical::Tail;
use ra_ap_syntax::ast::HasModuleItem;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, ast};
use std::collections::{BTreeSet, HashMap};

/// New-side and old-side line numbers (1-based) of code that means the same.
#[derive(Default)]
pub(super) struct SameMeaningLines {
    pub(super) added: BTreeSet<usize>,
    pub(super) removed: BTreeSet<usize>,
}

pub(super) fn same_meaning_lines(
    changed: &ChangedFile,
    new_source: &str,
    old_source: &str,
    opaque_new: &dyn Fn(usize) -> bool,
    opaque_old: &dyn Fn(usize) -> bool,
) -> SameMeaningLines {
    let mut result = SameMeaningLines::default();
    if changed.added_lines.is_empty() || changed.removed_lines.is_empty() {
        return result;
    }
    let Some((new, old)) = Side::of(new_source).zip(Side::of(old_source)) else {
        return result;
    };
    let mut changed_new: Vec<usize> = changed
        .added_lines
        .iter()
        .map(|line| line.new_side_line)
        .collect();
    let mut changed_old: Vec<usize> = changed.removed_lines.iter().map(|line| line.line).collect();
    changed_new.sort_unstable();
    changed_old.sort_unstable();
    let mut found = Found::default();
    let mut paired = (Vec::new(), Vec::new());
    for (key, new_body) in &new.bodies {
        let Some((new_body, old_body)) = new_body
            .as_ref()
            .zip(old.bodies.get(key).and_then(Option::as_ref))
        else {
            continue;
        };
        paired.0.extend(function_range(new_body));
        paired.1.extend(function_range(old_body));
        let (new_lines, old_lines) = (new.lines_of(new_body), old.lines_of(old_body));
        let touches = |lines: &(usize, usize), changed: &[usize]| {
            let at = changed.partition_point(|line| *line < lines.0);
            changed.get(at).is_some_and(|line| *line <= lines.1)
        };
        if !touches(&new_lines, &changed_new) && !touches(&old_lines, &changed_old) {
            continue;
        }
        found.compare(new_body, old_body, Tail::Returned);
    }
    result.added = new.lines_only(&found.new, &paired.0);
    result.removed = old.lines_only(&found.old, &paired.1);
    result.added.retain(|line| !opaque_new(*line));
    result.removed.retain(|line| !opaque_old(*line));
    result
}

/// The statement nodes of one side, by whether they mean what they did.
#[derive(Default)]
struct Verdicts {
    same: Vec<SyntaxNode>,
    /// What an edited statement holds outside the blocks that were compared on
    /// their own.
    edited: Vec<SyntaxToken>,
}

#[derive(Default)]
struct Found {
    new: Verdicts,
    old: Verdicts,
}

impl Found {
    /// Compare two statement lists: as a whole, then statement by statement.
    fn compare(&mut self, new: &SyntaxNode, old: &SyntaxNode, tail: Tail) {
        if canonical::list(new, tail) == canonical::list(old, tail) {
            self.new.same.push(new.clone());
            self.old.same.push(old.clone());
            return;
        }
        let (new, old) = (statements(new), statements(old));
        let form = |statements: &[SyntaxNode]| -> Vec<String> {
            let last = statements.len().saturating_sub(1);
            statements
                .iter()
                .enumerate()
                .map(|(at, node)| {
                    canonical::statement(node, if at == last { tail } else { Tail::Value })
                })
                .collect()
        };
        let (new_forms, old_forms) = (form(&new), form(&old));
        let start = new_forms
            .iter()
            .zip(&old_forms)
            .take_while(|(new, old)| new == old)
            .count();
        let end = new_forms[start..]
            .iter()
            .rev()
            .zip(old_forms[start..].iter().rev())
            .take_while(|(new, old)| new == old)
            .count();
        let (new_end, old_end) = (new.len() - end, old.len() - end);
        for at in (0..start).chain(new_end..new.len()) {
            self.new.same.push(new[at].clone());
        }
        for at in (0..start).chain(old_end..old.len()) {
            self.old.same.push(old[at].clone());
        }
        let (new_middle, old_middle) = (&new[start..new_end], &old[start..old_end]);
        if new_middle.len() != old_middle.len() {
            self.new.edited.extend(new_middle.iter().flat_map(tokens));
            self.old.edited.extend(old_middle.iter().flat_map(tokens));
            return;
        }
        for (at, (new, old)) in new_middle.iter().zip(old_middle).enumerate() {
            if new_forms[start + at] == old_forms[start + at] {
                self.new.same.push(new.clone());
                self.old.same.push(old.clone());
            } else {
                self.compare_inside(new, old);
            }
        }
    }

    /// Compare the blocks of two statements that differ, so an edit in one
    /// branch leaves a rewrite in another branch alone.
    fn compare_inside(&mut self, new: &SyntaxNode, old: &SyntaxNode) {
        let (new_blocks, old_blocks) = (outer_blocks(new), outer_blocks(old));
        let paired = new.kind() == old.kind() && new_blocks.len() == old_blocks.len();
        let outside = |statement: &SyntaxNode, blocks: &[SyntaxNode]| {
            tokens(statement)
                .filter(|token| {
                    !paired
                        || !blocks
                            .iter()
                            .any(|block| block.text_range().contains_range(token.text_range()))
                })
                .collect::<Vec<_>>()
        };
        self.new.edited.extend(outside(new, &new_blocks));
        self.old.edited.extend(outside(old, &old_blocks));
        if paired {
            for (new, old) in new_blocks.iter().zip(&old_blocks) {
                self.compare(new, old, Tail::Value);
            }
        }
    }
}

/// The statements of a list and its last expression.
fn statements(list: &SyntaxNode) -> Vec<SyntaxNode> {
    list.children()
        .filter(|node| node.kind() != SyntaxKind::ATTR)
        .collect()
}

/// The statement lists of `node` that stand in no other one of it.
fn outer_blocks(node: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut blocks: Vec<SyntaxNode> = Vec::new();
    for inner in node.descendants() {
        if inner.kind() == SyntaxKind::STMT_LIST
            && !blocks
                .last()
                .is_some_and(|block| block.text_range().contains_range(inner.text_range()))
        {
            blocks.push(inner);
        }
    }
    blocks
}

fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
}

/// The range of the function whose body `list` is.
fn function_range(list: &SyntaxNode) -> Option<TextRange> {
    let function = list.ancestors().find_map(ast::Fn::cast)?;
    Some(function.syntax().text_range())
}

/// One file: the body of each function by its owner and header, or `None` when
/// two functions share them.
struct Side {
    file: SyntaxNode,
    lines: LineIndex,
    bodies: HashMap<String, Option<SyntaxNode>>,
}

impl Side {
    fn of(source: &str) -> Option<Self> {
        let file = parse_clean_source_file_memoized(source)?.tree();
        let mut side = Self {
            file: file.syntax().clone(),
            lines: LineIndex::new(source),
            bodies: HashMap::new(),
        };
        for item in file.items() {
            side.read(item.syntax(), "");
        }
        Some(side)
    }

    fn read(&mut self, item: &SyntaxNode, owner: &str) {
        let header = |before: &SyntaxNode| {
            let mut key = owner.to_owned();
            key.push('{');
            for token in tokens(item) {
                if token.text_range().start() >= before.text_range().start() {
                    break;
                }
                if let Some(text) = canonical::token_text(&token) {
                    key.push(' ');
                    key.push_str(&text);
                }
            }
            key
        };
        let mut members = |block: &SyntaxNode, items: Vec<SyntaxNode>| {
            let owner = header(block);
            for item in items {
                self.read(&item, &owner);
            }
        };
        let assoc = |list: &ast::AssocItemList| {
            let items = list.assoc_items().map(|item| item.syntax().clone());
            items.collect::<Vec<_>>()
        };
        match ast::Item::cast(item.clone()) {
            Some(ast::Item::Fn(function)) => {
                if let Some(list) = function.body().and_then(|body| body.stmt_list()) {
                    let key = header(list.syntax());
                    self.bodies
                        .entry(key)
                        .and_modify(|known| *known = None)
                        .or_insert_with(|| Some(list.syntax().clone()));
                }
            }
            Some(ast::Item::Module(module)) => {
                if let Some(list) = module.item_list() {
                    let items = list.items().map(|item| item.syntax().clone()).collect();
                    members(list.syntax(), items);
                }
            }
            Some(ast::Item::Impl(item)) => {
                if let Some(list) = item.assoc_item_list() {
                    members(list.syntax(), assoc(&list));
                }
            }
            Some(ast::Item::Trait(item)) => {
                if let Some(list) = item.assoc_item_list() {
                    members(list.syntax(), assoc(&list));
                }
            }
            _ => {}
        }
    }

    fn lines_of(&self, node: &SyntaxNode) -> (usize, usize) {
        let range = node.text_range();
        (
            self.lines.line(range.start()),
            self.lines.line_for_range_end(range.end()),
        )
    }

    /// The lines that hold a token of the same statements and none of an
    /// edited one or of code outside the `paired` functions.
    fn lines_only(&self, verdicts: &Verdicts, paired: &[TextRange]) -> BTreeSet<usize> {
        if verdicts.same.is_empty() {
            return BTreeSet::new();
        }
        let mut paired = paired.to_vec();
        paired.sort_unstable_by_key(|range| range.start());
        let outside = tokens(&self.file).filter(|token| {
            let at = token.text_range().start();
            let next = paired.partition_point(|range| range.start() <= at);
            !paired[..next].last().is_some_and(|range| at < range.end())
        });
        let lines = |token: &SyntaxToken| {
            let range = token.text_range();
            self.lines.line(range.start())..=self.lines.line_for_range_end(range.end())
        };
        let mut edited: BTreeSet<usize> = verdicts.edited.iter().flat_map(lines).collect();
        edited.extend(outside.flat_map(|token| lines(&token)));
        verdicts
            .same
            .iter()
            .flat_map(tokens)
            .flat_map(|token| lines(&token))
            .filter(|line| !edited.contains(line))
            .collect()
    }
}

#[cfg(test)]
mod tests;
