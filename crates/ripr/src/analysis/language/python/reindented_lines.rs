//! Lines a diff only re-indented (#21333), the Python side of
//! RIPR-SPEC-0348 Rule 9.
//!
//! Wrapping code in `if ready:` or `try:` makes git report every line of the
//! old body as removed and added again. The wrapper is the change a test
//! should notice, not each line inside it.
//!
//! In Python the indentation is the block, so a line whose text is unchanged
//! can still have moved into or out of one. The blocks around each line are
//! therefore read from the token stream of both versions. A finding is
//! dropped only when the diff purely wrapped or purely unwrapped the line, and
//! every block and bracket it entered or left was added or removed as a whole
//! and has a finding of its own. A line that leaves an `if` that stays keeps
//! its finding, and so does every line of a file that cannot be read.

use super::{ChangedFile, Finding};
use crate::analysis::diff::{ChangedLine, unchanged_lines};
use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Drop the findings in `findings[first..]`, which all belong to `changed`,
/// that sit on a line the diff only re-indented.
pub(super) fn drop_reindented_line_findings(
    changed: &ChangedFile,
    new_source: &str,
    old_source: &str,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    findings: &mut Vec<Finding>,
    first: usize,
) {
    let reported_new: BTreeSet<usize> = findings[first..]
        .iter()
        .filter(|finding| finding.base_line.is_none())
        .map(|finding| finding.probe.location.line)
        .collect();
    let reported_old: BTreeSet<usize> = findings[first..]
        .iter()
        .filter_map(|finding| finding.base_line)
        .collect();
    let quiet = reindented_lines(
        changed,
        new_source,
        old_source,
        counterparts,
        &reported_new,
        &reported_old,
    );
    if quiet.is_empty() {
        return;
    }
    let (new_lines, old_lines): (BTreeSet<usize>, BTreeSet<usize>) = quiet.into_iter().unzip();
    let mut position = 0;
    findings.retain(|finding| {
        let quiet = match finding.base_line {
            Some(base_line) => old_lines.contains(&base_line),
            // One finding can stand for a whole wrapped statement (#21522),
            // and any of its lines can hold the change.
            None => {
                let line = finding.probe.location.line;
                let covered = finding.probe.expression.lines().count().max(1);
                (line..line + covered).all(|line| new_lines.contains(&line))
            }
        };
        position += 1;
        position <= first || !quiet
    });
}

/// The changed lines that were only re-indented, as `(new line, old line)`.
/// `reported_new` and `reported_old` hold the lines with a finding.
fn reindented_lines(
    changed: &ChangedFile,
    new_source: &str,
    old_source: &str,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    reported_new: &BTreeSet<usize>,
    reported_old: &BTreeSet<usize>,
) -> BTreeSet<(usize, usize)> {
    let removed_texts: BTreeSet<&str> = changed
        .removed_lines
        .iter()
        .map(|l| l.text.trim())
        .collect();
    if !changed
        .added_lines
        .iter()
        .any(|added| removed_texts.contains(added.text.trim()))
    {
        return BTreeSet::new();
    }
    let (Some(new), Some(old)) = (Side::read(new_source), Side::read(old_source)) else {
        return BTreeSet::new();
    };
    let old_lines: Vec<&str> = old_source.lines().collect();
    let new_lines: Vec<&str> = new_source.lines().collect();
    let old_line_of = unchanged_lines(changed, &old_lines, &new_lines);
    let new_line_of: HashMap<usize, usize> = old_line_of.iter().map(|(n, o)| (*o, *n)).collect();
    // A statement whose text was edited is still the same statement.
    let edited: BTreeMap<usize, usize> = counterparts
        .iter()
        .filter(|(new, old)| !old_line_of.contains_key(new) && !new_line_of.contains_key(&old.line))
        .map(|(new, old)| (*new, old.line))
        .collect();
    let edited_old: BTreeMap<usize, usize> = edited.iter().map(|(n, o)| (*o, *n)).collect();
    let old_of = |line: usize| {
        old_line_of
            .get(&line)
            .or_else(|| edited.get(&line))
            .copied()
    };
    let new_of = |line: usize| {
        new_line_of
            .get(&line)
            .or_else(|| edited_old.get(&line))
            .copied()
    };
    // An old line without a finding of its own can be reported on the new
    // line git pairs it with.
    let carries_other_change = |new: usize, old: usize| {
        counterparts
            .get(&new)
            .is_some_and(|removed| removed.line != old && !new_line_of.contains_key(&removed.line))
    };

    changed
        .added_lines
        .iter()
        .filter_map(|added| Some((added.line, *old_line_of.get(&added.line)?)))
        .filter(|(new_line, old_line)| {
            let (Some(here), Some(there)) = (new.around(*new_line), old.around(*old_line)) else {
                return false;
            };
            let entered = own_openers(here, there, old_of);
            let left = own_openers(there, here, new_of);
            // A line that left one block and entered another may run under
            // other conditions than before, so only a pure wrap or unwrap is
            // quiet.
            !carries_other_change(*new_line, *old_line)
                && (entered.is_empty() || left.is_empty())
                && new.accounted_for(&entered, old_of, reported_new)
                && old.accounted_for(&left, new_of, reported_old)
        })
        .collect()
}

/// One version of the file.
#[derive(Default)]
struct Side {
    /// Everything that encloses a line, for each line that starts with a
    /// token of its own.
    around: BTreeMap<usize, Vec<Opener>>,
    /// The first and last line of each header that opens a block, grouped by
    /// compound statement: an `if` with its `elif` and `else`.
    statements: Vec<Vec<(usize, usize)>>,
}

/// What opened a block or a bracket.
#[derive(Clone, Copy)]
struct Opener {
    /// The line it starts on.
    line: usize,
    /// Its statement in [`Side::statements`]; `None` for a bracket.
    statement: Option<usize>,
}

impl Side {
    fn read(source: &str) -> Option<Self> {
        let mut side = Self::default();
        let mut open: Vec<Opener> = Vec::new();
        // The logical line being read: its first and last line, and whether
        // it continues the statement whose block just closed.
        let mut logical: Option<(usize, usize, bool)> = None;
        let mut header = (0, 0, false);
        let mut closed: Option<usize> = None;
        let (mut line, mut scanned) = (1usize, 0usize);
        // The line the last token ended on.
        let mut last_line = 0usize;
        for token in lex(source, Mode::Module) {
            let (token, range) = token.ok()?;
            let mut line_at = |offset: usize| {
                line += source
                    .get(scanned..offset)
                    .map_or(0, |gap| gap.matches('\n').count());
                scanned = scanned.max(offset);
                line
            };
            match token {
                Tok::EndOfFile => continue,
                Tok::Newline => {
                    if let Some(read) = logical.take() {
                        header = read;
                    }
                    continue;
                }
                Tok::Indent => {
                    let statement = match closed.filter(|_| header.2) {
                        Some(statement) => statement,
                        None => {
                            side.statements.push(Vec::new());
                            side.statements.len() - 1
                        }
                    };
                    side.statements[statement].push((header.0, header.1));
                    open.push(Opener {
                        line: header.0,
                        statement: Some(statement),
                    });
                    continue;
                }
                Tok::Dedent => {
                    closed = open.pop().and_then(|opener| opener.statement);
                    continue;
                }
                _ => {}
            }
            let start = line_at(usize::from(range.start()));
            let end = line_at(usize::from(range.end()));
            // A line inside a string has no token of its own, one where a
            // string ends holds content too, and one after a backslash
            // belongs to the line before it.
            let continued =
                logical.is_some() && open.last().is_none_or(|opener| opener.statement.is_some());
            if start != last_line && !continued {
                side.around.insert(start, open.clone());
            }
            last_line = end;
            let continues = matches!(token, Tok::Elif | Tok::Else | Tok::Except | Tok::Finally);
            match &mut logical {
                Some(read) => read.1 = end,
                None => {
                    logical = Some((start, end, continues));
                    if !continues {
                        closed = None;
                    }
                }
            }
            match token {
                Tok::Lpar | Tok::Lsqb | Tok::Lbrace => open.push(Opener {
                    line: start,
                    statement: None,
                }),
                Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                    open.pop();
                }
                _ => {}
            }
        }
        Some(side)
    }

    fn around(&self, line: usize) -> Option<&[Opener]> {
        self.around.get(&line).map(Vec::as_slice)
    }

    /// Whether each opener belongs to a statement this diff added or removed
    /// that has a finding.
    fn accounted_for(
        &self,
        openers: &[Opener],
        counterpart: impl Fn(usize) -> Option<usize>,
        reported: &BTreeSet<usize>,
    ) -> bool {
        openers.iter().all(|opener| {
            counterpart(opener.line).is_none()
                && match opener.statement {
                    None => reported.contains(&opener.line),
                    Some(statement) => self.statements[statement].iter().any(|(start, end)| {
                        counterpart(*start).is_none()
                            && reported.range(*start..=*end).next().is_some()
                    }),
                }
        })
    }
}

/// The openers of `here` that do not enclose the line on the other side.
fn own_openers(
    here: &[Opener],
    there: &[Opener],
    counterpart: impl Fn(usize) -> Option<usize>,
) -> Vec<Opener> {
    here.iter()
        .filter(|opener| {
            !counterpart(opener.line)
                .is_some_and(|line| there.iter().any(|other| other.line == line))
        })
        .copied()
        .collect()
}

#[cfg(test)]
mod tests;
