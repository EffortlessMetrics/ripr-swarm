//! Lines a diff only re-indented (#21334).
//!
//! Wrapping Rust code in `if ready {` or another block makes git report
//! every line of the old body as removed and added again. The text did not
//! change, so the wrapper is the change a test should notice, not each line
//! inside it. A probe on such a line is dropped, on the new side and on the
//! old side. This is the TypeScript rule of #21326 (RIPR-SPEC-0348 Rule 7)
//! read with a Rust code mask.
//!
//! The rule fails closed. The line's text apart from its indentation must be
//! unchanged and must keep its place among the lines around it. Every block
//! that encloses it on one side only must have a probe of its own, so a line
//! that moved into a block ripr says nothing about keeps its probe. Only
//! wrapping or unwrapping counts: a line that left one block and entered
//! another keeps its probe, and so does a line whose enclosing blocks did
//! not change at all. A line inside a multi-line string literal (whose
//! indentation is content) or on the line that opens one, on a line with a position macro (`column!`), a
//! token macro (`stringify!`) or a workspace macro invocation keeps its
//! probe, and so does every line when either side cannot be read. Two equal
//! lines whose probes share no family are different code (a struct field
//! `T: Clone,` and a `where` bound `T: Clone,`), so both keep their probes.
//!
//! A probe stands on one line and can cover more: a call whose arguments
//! follow it, an error path whose `?` ends the statement, a `macro_rules!`.
//! So the whole statement around the line must be the same code on both
//! sides, and a line that was a comment there is not the same code.

mod covered_lines;

use self::covered_lines::CoveredLines;
use super::SeededProbe;
use crate::analysis::diff::ChangedFile;
use crate::analysis::extract::mask_comments_and_strings;
use crate::domain::ProbeFamily;
use std::collections::{BTreeSet, HashMap};

/// Largest replaced block, in old lines times new lines, that is aligned.
const MAX_ALIGNMENT_CELLS: usize = 4_000_000;

/// Lines on which a re-indented line keeps its probe whatever its blocks.
pub(super) struct Guards<'a> {
    pub(super) new: &'a [&'a BTreeSet<usize>],
    pub(super) old: &'a [&'a BTreeSet<usize>],
    /// Continuation lines of multi-line string literals on each side. Their
    /// indentation is string content, so they and the line each string
    /// starts on keep their probes.
    pub(super) new_strings: &'a BTreeSet<usize>,
    pub(super) old_strings: &'a BTreeSet<usize>,
}

/// Whether `line` is inside a multi-line string or starts one.
fn in_or_opens_string(continuations: &BTreeSet<usize>, line: usize) -> bool {
    continuations.contains(&line) || continuations.contains(&(line + 1))
}

/// Drops the probes of `changed` that sit on a line the diff only
/// re-indented into or out of blocks that carry probes of their own.
pub(super) fn drop_reindented_line_probes(
    changed: &ChangedFile,
    new_source: &str,
    old_source: &str,
    guards: &Guards<'_>,
    probes: &mut Vec<SeededProbe>,
) {
    let added_texts: BTreeSet<&str> = changed.added_lines.iter().map(|l| l.text.trim()).collect();
    if probes.is_empty()
        || !changed
            .removed_lines
            .iter()
            .any(|removed| added_texts.contains(removed.text.trim()))
    {
        return;
    }
    let (Some(new_covered), Some(old_covered)) = (
        CoveredLines::read(new_source),
        CoveredLines::read(old_source),
    ) else {
        return;
    };
    let new = Side::read(new_source);
    let old = Side::read(old_source);
    let old_line_of = align(changed, &old.text, &new.text);
    let new_line_of: HashMap<usize, usize> = old_line_of.iter().map(|(n, o)| (*o, *n)).collect();
    let added: BTreeSet<usize> = changed.added_lines.iter().map(|l| l.line).collect();
    let removed: BTreeSet<usize> = changed.removed_lines.iter().map(|l| l.line).collect();

    // Which side each probe sits on: a probe with an `after` text is on the
    // new side; a removed-only probe names its old line by its `before` text,
    // and an ambiguous one names none.
    let sides: Vec<ProbeSide> = probes
        .iter()
        .map(|seeded| probe_side(changed, seeded))
        .collect();
    let counterparts = changed.replacement_counterparts();
    let reported_new: BTreeSet<usize> = sides
        .iter()
        .filter_map(|side| match side {
            ProbeSide::New(line) => Some(*line),
            _ => None,
        })
        .collect();
    let reported_old: BTreeSet<usize> = sides
        .iter()
        .filter_map(|side| match side {
            ProbeSide::Old(line) => Some(*line),
            _ => None,
        })
        .chain(
            counterparts
                .iter()
                .filter(|(line, _)| reported_new.contains(line))
                .map(|(_, removed)| removed.line),
        )
        .collect();
    // Equal text that ripr reads as different code on the two sides.
    let mut new_families: HashMap<usize, Vec<&ProbeFamily>> = HashMap::new();
    let mut old_families: HashMap<usize, Vec<&ProbeFamily>> = HashMap::new();
    for (side, seeded) in sides.iter().zip(probes.iter()) {
        match side {
            ProbeSide::New(line) => new_families.entry(*line).or_default(),
            ProbeSide::Old(line) => old_families.entry(*line).or_default(),
            ProbeSide::Unknown => continue,
        }
        .push(&seeded.probe.family);
    }
    let read_differently: BTreeSet<usize> = new_families
        .iter()
        .filter(|(line, here)| {
            old_line_of
                .get(line)
                .and_then(|old_line| old_families.get(old_line))
                .is_some_and(|there| !there.iter().any(|family| here.contains(family)))
        })
        .map(|(line, _)| *line)
        .collect();
    let guarded = |new_line: usize, old_line: usize| {
        read_differently.contains(&new_line)
            || guards.new.iter().any(|set| set.contains(&new_line))
            || guards.old.iter().any(|set| set.contains(&old_line))
            || in_or_opens_string(guards.new_strings, new_line)
            || in_or_opens_string(guards.old_strings, old_line)
    };
    let reindented_only = |new_line: usize, old_line: usize| {
        if !added.contains(&new_line) || !removed.contains(&old_line) || guarded(new_line, old_line)
        {
            return false;
        }
        let (Some(new_text), Some(old_text)) =
            (new.text.get(new_line - 1), old.text.get(old_line - 1))
        else {
            return false;
        };
        if new_text.trim() != old_text.trim() || new_text.trim().is_empty() {
            return false;
        }
        // Equal text that is code on one side and a comment on the other.
        if new.code.get(new_line - 1) != old.code.get(old_line - 1) {
            return false;
        }
        let same_statement = new_covered
            .around(new_line)
            .zip(old_covered.around(old_line))
            .is_some_and(|(here, there)| {
                here.iter()
                    .map(|line| old_line_of.get(line))
                    .collect::<Option<BTreeSet<_>>>()
                    .is_some_and(|paired| paired == there.iter().collect())
            });
        if !same_statement {
            return false;
        }
        let entered = new.own_blocks(new_line, &old_line_of, &reported_new, &old, old_line);
        let left = old.own_blocks(old_line, &new_line_of, &reported_old, &new, new_line);
        // Entering blocks is wrapping and leaving them is unwrapping. Both at
        // once is a rewrite, and neither is a plain re-indent.
        matches!((entered, left), (Some(0), Some(1..)) | (Some(1..), Some(0)))
    };
    let mut position = 0;
    probes.retain(|_| {
        let pair = match sides[position] {
            ProbeSide::New(new_line) => old_line_of
                .get(&new_line)
                .map(|old_line| (new_line, *old_line)),
            ProbeSide::Old(old_line) => new_line_of
                .get(&old_line)
                .map(|new_line| (*new_line, old_line)),
            ProbeSide::Unknown => None,
        };
        position += 1;
        !pair.is_some_and(|(new_line, old_line)| reindented_only(new_line, old_line))
    });
}

#[derive(Clone, Copy)]
enum ProbeSide {
    New(usize),
    Old(usize),
    Unknown,
}

fn probe_side(changed: &ChangedFile, seeded: &SeededProbe) -> ProbeSide {
    let probe = &seeded.probe;
    if probe.after.is_some() {
        return ProbeSide::New(probe.location.line);
    }
    let Some(before) = probe.before.as_deref().map(str::trim) else {
        return ProbeSide::Unknown;
    };
    let matches: Vec<usize> = changed
        .removed_lines
        .iter()
        .filter(|removed| {
            removed.new_side_line == probe.location.line && removed.text.trim() == before
        })
        .map(|removed| removed.line)
        .collect();
    match matches.as_slice() {
        [only] => ProbeSide::Old(*only),
        _ => ProbeSide::Unknown,
    }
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
}

impl<'a> Side<'a> {
    fn read(source: &'a str) -> Self {
        let mask = mask_comments_and_strings(source);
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
        }
    }

    /// How many blocks enclose `line` here but not `other_line` on the `other`
    /// side. `None` when one of them, or the line before, decides whether
    /// `line` runs and has no probe of its own.
    fn own_blocks(
        &self,
        line: usize,
        other_line_of: &HashMap<usize, usize>,
        reported: &BTreeSet<usize>,
        other: &Side<'_>,
        other_line: usize,
    ) -> Option<usize> {
        let here = self.enclosing.get(line.checked_sub(1)?)?;
        let there = other.enclosing.get(other_line.checked_sub(1)?)?;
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
    /// a probe.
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
/// whether it runs: `if ready`, `else`, `Some(x) =>`, `total =`.
fn governs_next_line(code: &str) -> bool {
    if code.ends_with(['{', ';', '}', ',', '(', '[']) {
        return false;
    }
    let word: String = code
        .trim_start_matches(['}', ' '])
        .chars()
        .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect();
    matches!(
        word.as_str(),
        "if" | "else" | "for" | "while" | "loop" | "match" | "unsafe"
    ) || code.starts_with(')')
        || code.ends_with([':', '=', '>', '?', '&', '|', '+', '-', '*', '/', '<', '.'])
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
