//! Statements with no partner, and the restyled lines a finding about them may
//! sit on.

use super::{MAX_PAIRS, Pairs, Ranges, Statement, lines_of, outside};
use crate::domain::Finding;
use std::collections::BTreeSet;

type Spans = Vec<(usize, usize)>;

/// A statement that only one version has.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unpaired {
    /// Whether the new version has it.
    new: bool,
    lines: BTreeSet<usize>,
    /// The statements without a partner in the other version that make a call
    /// of the same name: the two may be one edited statement.
    counterparts: Vec<usize>,
    /// The lines of paired statements in the same function that make a call of
    /// the same name or are the same statement.
    alike_new: BTreeSet<usize>,
    alike_old: BTreeSet<usize>,
}

/// One statement of a function, with the calls written outside its lists.
struct Entry<S> {
    statement: S,
    own: Vec<(usize, usize)>,
    calls: BTreeSet<String>,
    alone: bool,
}

impl<S: Statement> Entry<S> {
    fn calls_alike(&self, other: &Self) -> bool {
        !self.calls.is_disjoint(&other.calls)
    }
}

impl Pairs<'_> {
    pub(super) fn take_alone(&mut self) -> (Spans, Spans) {
        (
            std::mem::take(&mut self.new.alone),
            std::mem::take(&mut self.old.alone),
        )
    }

    /// Records the statements found without a partner in one function, given
    /// the statement lists of its two versions.
    pub(super) fn name_look_alikes<S: Statement>(&mut self, new: Vec<Vec<S>>, old: Vec<Vec<S>>) {
        let (new_alone, old_alone) = self.take_alone();
        if new_alone.is_empty() && old_alone.is_empty() {
            return;
        }
        let new = entries(&self.new, new, &new_alone);
        let old = entries(&self.old, old, &old_alone);
        let first = self.unpaired.len();
        let numbers = |list: &[Entry<S>], first: usize| {
            let mut next = first;
            list.iter()
                .map(|entry| {
                    entry.alone.then(|| {
                        next += 1;
                        next - 1
                    })
                })
                .collect::<Vec<_>>()
        };
        let new_numbers = numbers(&new, first);
        let old_numbers = numbers(&old, first + new_numbers.iter().flatten().count());
        for (is_new, list, others, other_numbers) in [
            (true, &new, &old, &old_numbers),
            (false, &old, &new, &new_numbers),
        ] {
            let comparable = list.iter().filter(|entry| entry.alone).count()
                * (new.len() + old.len())
                <= MAX_PAIRS;
            for entry in list.iter().filter(|entry| entry.alone) {
                let alike = |side: &Ranges<'_>, list: &[Entry<S>]| {
                    let mut ranges = Vec::new();
                    for other in list.iter().filter(|other| !other.alone) {
                        if comparable && other.statement.same(&entry.statement) {
                            ranges.push(other.statement.span());
                        } else if other.calls_alike(entry) {
                            ranges.extend(&other.own);
                        }
                    }
                    side.lines_of(&ranges)
                };
                let side = if is_new { &self.new } else { &self.old };
                let unpaired = Unpaired {
                    new: is_new,
                    lines: side.lines_of(&entry.own),
                    counterparts: others
                        .iter()
                        .zip(other_numbers)
                        .filter(|(other, _)| other.calls_alike(entry))
                        .filter_map(|(_, number)| *number)
                        .collect(),
                    alike_new: alike(&self.new, &new),
                    alike_old: alike(&self.old, &old),
                };
                self.unpaired.push(unpaired);
            }
        }
    }
}

/// Every statement in `lists`, those of inner lists too, without the functions
/// and classes defined there.
fn entries<S: Statement>(
    side: &Ranges<'_>,
    lists: Vec<Vec<S>>,
    alone: &[(usize, usize)],
) -> Vec<Entry<S>> {
    let mut found = Vec::new();
    let mut open: Vec<S> = lists.into_iter().flatten().collect();
    while let Some(statement) = open.pop() {
        if statement.definition().is_some() {
            continue;
        }
        let span = statement.span();
        let lists = statement.lists();
        let own = outside(span, &lists);
        open.extend(lists.into_iter().flatten());
        found.push(Entry {
            calls: own
                .iter()
                .filter_map(|&(from, to)| side.source.get(from..to))
                .flat_map(called_names)
                .collect(),
            alone: (alone.iter()).any(|&(from, to)| from <= span.0 && span.1 <= to),
            statement,
            own,
        });
    }
    found
}

/// The names written right before a `(`. A string or a comment may add one,
/// which only keeps a finding more.
fn called_names(text: &str) -> impl Iterator<Item = String> + '_ {
    text.match_indices('(').filter_map(|(at, _)| {
        let before = text[..at].trim_end_matches([' ', '\t']);
        let before = before.strip_suffix("?.").unwrap_or(before);
        let start = before
            .rfind(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$')
            .map_or(0, |at| {
                at + before[at..].chars().next().map_or(1, char::len_utf8)
            });
        let name = &before[start..];
        (!name.is_empty() && !KEYWORDS.contains(&name)).then(|| name.to_string())
    })
}

/// Words that stand before a `(` and call nothing.
const KEYWORDS: [&str; 24] = [
    "and", "assert", "await", "case", "catch", "elif", "else", "except", "for", "function", "if",
    "in", "is", "lambda", "not", "of", "or", "return", "switch", "throw", "typeof", "while",
    "with", "yield",
];

/// The quiet findings that have to stay because nothing else speaks for a
/// statement without a partner.
pub(super) fn look_alikes_that_speak(
    unpaired: &[Unpaired],
    findings: &[Finding],
    quiet: &[bool],
) -> BTreeSet<usize> {
    let on =
        |finding: &Finding, new: &BTreeSet<usize>, old: &BTreeSet<usize>| match finding.base_line {
            Some(line) => old.contains(&line),
            None => lines_of(finding).any(|line| new.contains(&line)),
        };
    let none = BTreeSet::new();
    let has_its_own: Vec<bool> = unpaired
        .iter()
        .map(|one| {
            let (new, old) = if one.new {
                (&one.lines, &none)
            } else {
                (&none, &one.lines)
            };
            (findings.iter().zip(quiet)).any(|(finding, quiet)| !quiet && on(finding, new, old))
        })
        .collect();
    let mut taken = vec![false; unpaired.len()];
    let mut speaking = BTreeSet::new();
    for (at, one) in unpaired.iter().enumerate() {
        if has_its_own[at] || one.alike_new.is_empty() && one.alike_old.is_empty() {
            continue;
        }
        let counterpart =
            (one.counterparts.iter()).find(|&&other| has_its_own[other] && !taken[other]);
        if let Some(&other) = counterpart {
            taken[other] = true;
            continue;
        }
        speaking.extend(
            (findings.iter().zip(quiet).enumerate())
                .filter(|(_, (finding, quiet))| {
                    **quiet && on(finding, &one.alike_new, &one.alike_old)
                })
                .map(|(position, _)| position),
        );
    }
    speaking
}
