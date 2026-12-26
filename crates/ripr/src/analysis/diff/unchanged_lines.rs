//! Pairs the lines a diff left alone, apart from their indentation
//! (#21326, #21333).

use super::ChangedFile;
use std::collections::{BTreeSet, HashMap};

/// Largest replaced block, in old lines times new lines, that is aligned.
const MAX_ALIGNMENT_CELLS: usize = 4_000_000;

/// Each new line that is an old line, unchanged or re-indented, with that old
/// line. Order is kept: within a replaced block the pairs are a longest common
/// subsequence of the two sides' trimmed text. A lone `}` or blank line that
/// git kept inside the block does not split it, because git may have matched
/// the brace of another block.
pub(crate) fn unchanged_lines(
    changed: &ChangedFile,
    old: &[&str],
    new: &[&str],
) -> HashMap<usize, usize> {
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
