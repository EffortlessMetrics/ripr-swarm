//! Lines a diff only re-indented (#21326).
//!
//! Wrapping code in `try {` or `if (ready) {` makes git report every line of
//! the old body as removed and added again. The text did not change, so the
//! wrapper is the change a test should notice, not each line inside it. A
//! finding on such a line is dropped, on the new side and on the old side.
//!
//! The rule fails closed. The line's text apart from its indentation must be
//! unchanged and must keep its place among the lines around it. Every block
//! that encloses it on one side only must have a finding of its own, so a
//! line that moved into a block ripr says nothing about keeps its finding.
//! Only wrapping or unwrapping counts: a line that left one block and entered
//! another keeps its finding. A
//! line inside a construct whose indentation is content (a template literal)
//! keeps its finding too, and so does every line of a file that does not
//! parse.

use super::comment_whitespace_only::{indentation_is_content_lines, reconstruct_old_source};
use super::tests_extract::byte_preserving_code_mask_for_source_type;
use super::{ChangedFile, Finding, source_type_for};
use crate::analysis::diff::ChangedLine;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Largest replaced block, in old lines times new lines, that is aligned.
const MAX_ALIGNMENT_CELLS: usize = 4_000_000;

/// Drop the findings in `findings[first..]`, which all belong to `changed`,
/// that sit on a line the diff only re-indented. Returns the kept positions
/// when anything was dropped, so positions held elsewhere can follow.
pub(super) fn drop_reindented_line_findings(
    changed: &ChangedFile,
    new_source: &str,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    findings: &mut Vec<Finding>,
    first: usize,
) -> Option<Vec<usize>> {
    let added_texts: BTreeSet<&str> = changed.added_lines.iter().map(|l| l.text.trim()).collect();
    if findings.len() == first
        || !changed
            .removed_lines
            .iter()
            .any(|removed| added_texts.contains(removed.text.trim()))
    {
        return None;
    }
    let old_source =
        reconstruct_old_source(new_source, &changed.added_lines, &changed.removed_lines)?;
    let source_type = source_type_for(&changed.path);
    let new = Side::read(
        new_source,
        &byte_preserving_code_mask_for_source_type(new_source, source_type)?,
        indentation_is_content_lines(&changed.path, new_source)?,
    );
    let old = Side::read(
        &old_source,
        &byte_preserving_code_mask_for_source_type(&old_source, source_type)?,
        indentation_is_content_lines(&changed.path, &old_source)?,
    );
    let old_line_of = align(changed, &old.text, &new.text);
    let new_line_of: HashMap<usize, usize> = old_line_of.iter().map(|(n, o)| (*o, *n)).collect();

    let reported_new: BTreeSet<usize> = findings[first..]
        .iter()
        .filter(|finding| finding.base_line.is_none())
        .map(|finding| finding.probe.location.line)
        .collect();
    let reported_old: BTreeSet<usize> = findings[first..]
        .iter()
        .filter_map(|finding| finding.base_line)
        .chain(
            counterparts
                .iter()
                .filter(|(line, _)| reported_new.contains(line))
                .map(|(_, removed)| removed.line),
        )
        .collect();
    let unchanged = |new_line: usize, old_line: usize| {
        if new.indentation_is_content(new_line) || old.indentation_is_content(old_line) {
            return false;
        }
        let entered = new.own_blocks(new_line, &old_line_of, &reported_new, &old, old_line);
        let left = old.own_blocks(old_line, &new_line_of, &reported_old, &new, new_line);
        // Entering blocks is wrapping and leaving them is unwrapping. Both at
        // once is a rewrite (`.catch((e) => {` became `.then(ok, (e) => {`),
        // and the line now answers to other callers.
        matches!((entered, left), (Some(0), Some(_)) | (Some(_), Some(0)))
    };
    let mut kept = Vec::with_capacity(findings.len());
    let mut position = 0;
    findings.retain(|finding| {
        let pair = match finding.base_line {
            Some(old_line) => new_line_of
                .get(&old_line)
                .map(|new_line| (*new_line, old_line)),
            None => {
                let new_line = finding.probe.location.line;
                old_line_of
                    .get(&new_line)
                    .map(|old_line| (new_line, *old_line))
            }
        };
        let keep = position < first || !pair.is_some_and(|(n, o)| unchanged(n, o));
        if keep {
            kept.push(position);
        }
        position += 1;
        keep
    });
    (kept.len() < position).then_some(kept)
}

/// One version of the file: its lines, and the brackets open around each.
struct Side<'a> {
    text: Vec<&'a str>,
    code: Vec<String>,
    /// For each line, the lines whose brackets are still open where it starts.
    enclosing: Vec<Vec<usize>>,
    /// For a line that closes a wrapped `(` and opens a block (`) {`), the
    /// line where that parenthesis opened.
    header_start: HashMap<usize, usize>,
    content_ranges: Vec<(usize, usize)>,
}

impl<'a> Side<'a> {
    fn read(source: &'a str, mask: &str, content_ranges: Vec<(usize, usize)>) -> Self {
        let mut open: Vec<usize> = Vec::new();
        let mut enclosing = Vec::new();
        let mut header_start = HashMap::new();
        let mut code = Vec::new();
        for (index, line) in mask.lines().enumerate() {
            let number = index + 1;
            let mut around = open.clone();
            around.dedup();
            enclosing.push(around);
            code.push(line.trim().to_string());
            for character in line.chars() {
                match character {
                    '{' | '(' | '[' => open.push(number),
                    '}' => {
                        open.pop();
                    }
                    ')' | ']' => {
                        if let Some(opened) = open.pop() {
                            let start = header_start.entry(number).or_insert(opened);
                            *start = opened.min(*start);
                        }
                    }
                    _ => {}
                }
            }
        }
        Self {
            text: source.lines().collect(),
            code,
            enclosing,
            header_start,
            content_ranges,
        }
    }

    fn indentation_is_content(&self, line: usize) -> bool {
        self.content_ranges
            .iter()
            .any(|(start, end)| (*start..=*end).contains(&line))
    }

    /// How many blocks enclose `line` here but not `other_line` on the `other`
    /// side. `None` when one of them, or the line before, decides whether
    /// `line` runs and has no finding of its own.
    fn own_blocks(
        &self,
        line: usize,
        other_line_of: &HashMap<usize, usize>,
        reported: &BTreeSet<usize>,
        other: &Side<'_>,
        other_line: usize,
    ) -> Option<usize> {
        let here = self.enclosing.get(line - 1)?;
        let there = other.enclosing.get(other_line - 1)?;
        let mut own = 0;
        for opener in here {
            let shared = other_line_of
                .get(opener)
                .is_some_and(|counterpart| there.contains(counterpart));
            if shared {
                continue;
            }
            if !self.is_reported(*opener, other_line_of, reported) {
                return None;
            }
            own += 1;
        }
        let before_is_harmless = self.line_before(line).is_none_or(|before| {
            other_line_of
                .get(&before)
                .is_some_and(|counterpart| other.line_before(other_line) == Some(*counterpart))
                || !governs_next_line(&self.code[before - 1])
                || self.is_reported(before, other_line_of, reported)
        });
        before_is_harmless.then_some(own)
    }

    /// Whether the changed line `opener`, or the wrapped header it ends, has
    /// a finding.
    fn is_reported(
        &self,
        opener: usize,
        other_line_of: &HashMap<usize, usize>,
        reported: &BTreeSet<usize>,
    ) -> bool {
        let start = self.header_start.get(&opener).copied().unwrap_or(opener);
        !other_line_of.contains_key(&opener) && reported.range(start..=opener).next().is_some()
    }

    fn line_before(&self, line: usize) -> Option<usize> {
        (1..line)
            .rev()
            .find(|before| !self.code[before - 1].is_empty())
    }
}

/// Whether the statement on `code` continues on the next line or decides
/// whether it runs: `if (ready)`, `else`, `case 1:`, `total =`.
fn governs_next_line(code: &str) -> bool {
    if code.ends_with(['{', ';', '}', ',', '(', '[']) {
        return false;
    }
    let word: String = code
        .trim_start_matches(['}', ' '])
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    matches!(word.as_str(), "if" | "else" | "for" | "while" | "do")
        || code.starts_with(')')
        || code.ends_with([':', '=', '?', '&', '|', '+', '-', '*', '/', '>', '<', '.'])
}

/// Each new line that is an old line, unchanged or re-indented, with that old
/// line. Order is kept: within a replaced block the pairs are a longest common
/// subsequence of the two sides' trimmed text. A lone `}` or blank line that
/// git kept inside the block does not split it, because git may have matched
/// the brace of another block.
fn align(changed: &ChangedFile, old: &[&str], new: &[&str]) -> HashMap<usize, usize> {
    let removed: BTreeSet<usize> = changed.removed_lines.iter().map(|l| l.line).collect();
    let added: BTreeSet<usize> = changed.added_lines.iter().map(|l| l.line).collect();
    let mut pairs = HashMap::new();
    let (mut old_line, mut new_line) = (1, 1);
    while old_line <= old.len() || new_line <= new.len() {
        let (old_start, new_start) = (old_line, new_line);
        loop {
            while removed.contains(&old_line) {
                old_line += 1;
            }
            while added.contains(&new_line) {
                new_line += 1;
            }
            let in_block = old_line > old_start || new_line > new_start;
            let kept = old.get(old_line - 1).zip(new.get(new_line - 1));
            if !in_block || kept.is_none_or(|(line, _)| line.contains(char::is_alphanumeric)) {
                break;
            }
            old_line += 1;
            new_line += 1;
        }
        let trimmed = |lines: &[&str], start: usize, end: usize| -> Vec<String> {
            lines
                .get(start - 1..end - 1)
                .unwrap_or_default()
                .iter()
                .map(|line| line.trim().to_string())
                .collect()
        };
        for (old_offset, new_offset) in common_subsequence(
            &trimmed(old, old_start, old_line),
            &trimmed(new, new_start, new_line),
        ) {
            pairs.insert(new_start + new_offset, old_start + old_offset);
        }
        if old_line <= old.len() && new_line <= new.len() {
            pairs.insert(new_line, old_line);
        }
        old_line += 1;
        new_line += 1;
    }
    pairs
}

fn common_subsequence(old: &[String], new: &[String]) -> Vec<(usize, usize)> {
    if old.is_empty() || new.is_empty() || old.len().saturating_mul(new.len()) > MAX_ALIGNMENT_CELLS
    {
        return Vec::new();
    }
    let width = new.len() + 1;
    let mut longest = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            longest[i * width + j] = if old[i] == new[j] {
                longest[(i + 1) * width + j + 1] + 1
            } else {
                longest[(i + 1) * width + j].max(longest[i * width + j + 1])
            };
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if longest[(i + 1) * width + j] >= longest[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}
