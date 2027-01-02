//! Lines a formatter or a style rule rewrote and nothing else (#23485), the
//! Python and TypeScript side of RIPR-SPEC-0348 Rule 11.
//!
//! `black` and `prettier` change quotes, commas, semicolons, parentheses and
//! line breaks, and style rules swap one spelling for another that means the
//! same. Each such line was reported as changed behavior. An adapter gives the
//! statements of both versions as syntax trees; this module pairs them and
//! names the lines on which every statement is the same tree.
//!
//! A line is named only when no statement that differs stands on it. Of a
//! statement that differs, only the statement lists inside it (the body of a
//! function, of an `if`) are compared further. The rest of its lines keep
//! their findings.
//!
//! A statement with no partner on the other side can have its finding on a line
//! that looks like it: the reader of removed calls takes another call of that
//! name, and of two equal lines Git shows the first as the added one. `Unpaired`
//! names those lines, and they keep their findings when nothing else speaks for
//! the statement.

mod unpaired;

use crate::domain::Finding;
use std::collections::BTreeSet;
use unpaired::Unpaired;

/// One statement, or one member of a class, of one version of a file.
pub(super) trait Statement: Clone {
    /// Whether both are the same tree, wherever they stand.
    fn same(&self, other: &Self) -> bool;
    /// The byte range of the source text it covers.
    fn span(&self) -> (usize, usize);
    /// The kind and name of the function or class it defines.
    fn definition(&self) -> Option<(&'static str, String)>;
    /// The statement lists it holds, outermost first and in source order.
    fn lists(&self) -> Vec<Vec<Self>>;
}

/// The 1-based lines of each version that were only restyled.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct RestyledLines {
    pub(super) new: BTreeSet<usize>,
    pub(super) old: BTreeSet<usize>,
    unpaired: Vec<Unpaired>,
}

pub(super) fn restyled_lines<S: Statement>(new: (&[S], &str), old: (&[S], &str)) -> RestyledLines {
    let mut pairs = Pairs {
        new: Ranges::of(new.1),
        old: Ranges::of(old.1),
        unpaired: Vec::new(),
    };
    pairs.compare(new.0, old.0);
    pairs.name_look_alikes(vec![new.0.to_vec()], vec![old.0.to_vec()]);
    RestyledLines {
        new: pairs.new.lines(),
        old: pairs.old.lines(),
        unpaired: pairs.unpaired,
    }
}

/// Byte ranges of one version.
struct Ranges<'a> {
    source: &'a str,
    /// Where each line starts.
    starts: Vec<usize>,
    same: Vec<(usize, usize)>,
    edited: Vec<(usize, usize)>,
    /// The statements without a partner in the function being compared.
    alone: Vec<(usize, usize)>,
}

struct Pairs<'a> {
    new: Ranges<'a>,
    old: Ranges<'a>,
    unpaired: Vec<Unpaired>,
}

impl Pairs<'_> {
    fn compare<S: Statement>(&mut self, new: &[S], old: &[S]) {
        let start = new.iter().zip(old).take_while(|(n, o)| n.same(o)).count();
        let end = new[start..]
            .iter()
            .rev()
            .zip(old[start..].iter().rev())
            .take_while(|(n, o)| n.same(o))
            .count();
        let (new_end, old_end) = (new.len() - end, old.len() - end);
        let spans = |list: &[S]| list.iter().map(S::span).collect::<Vec<_>>();
        self.new.same.extend(spans(&new[..start]));
        self.new.same.extend(spans(&new[new_end..]));
        self.old.same.extend(spans(&old[..start]));
        self.old.same.extend(spans(&old[old_end..]));
        let (new, old) = (&new[start..new_end], &old[start..old_end]);
        if new.len() == old.len() {
            for (new, old) in new.iter().zip(old) {
                self.compare_pair(new, old);
            }
            return;
        }
        let (mut from_new, mut from_old) = (0, 0);
        for (at_new, at_old) in in_order(new, old)
            .into_iter()
            .chain([(new.len(), old.len())])
        {
            self.compare_gap(&new[from_new..at_new], &old[from_old..at_old]);
            if let (Some(new), Some(old)) = (new.get(at_new), old.get(at_old)) {
                self.compare_pair(new, old);
            }
            (from_new, from_old) = (at_new + 1, at_old + 1);
        }
    }

    /// Statements between two matched ones, none of which has a match.
    fn compare_gap<S: Statement>(&mut self, new: &[S], old: &[S]) {
        if new.len() == old.len() {
            for (new, old) in new.iter().zip(old) {
                self.compare_pair(new, old);
            }
        } else {
            for (side, list) in [(&mut self.new, new), (&mut self.old, old)] {
                side.edited.extend(list.iter().map(S::span));
                side.alone.extend(list.iter().map(S::span));
            }
        }
    }

    fn compare_pair<S: Statement>(&mut self, new: &S, old: &S) {
        if new.same(old) {
            self.new.same.push(new.span());
            self.old.same.push(old.span());
            return;
        }
        let (new_lists, old_lists) = (new.lists(), old.lists());
        if new_lists.len() != old_lists.len() {
            self.new.edited.push(new.span());
            self.old.edited.push(old.span());
            return;
        }
        self.new.outside(new.span(), &new_lists);
        self.old.outside(old.span(), &old_lists);
        let definition = new.definition().is_some();
        let around = definition.then(|| self.take_alone());
        for (new, old) in new_lists.iter().zip(&old_lists) {
            self.compare(new, old);
        }
        if let Some((new, old)) = around {
            self.name_look_alikes(new_lists, old_lists);
            (self.new.alone, self.old.alone) = (new, old);
        }
    }
}

/// Most pairs of statements compared to align two lists of unequal length.
const MAX_PAIRS: usize = 40_000;

/// The longest run of matches in the same order: the same tree, or a
/// definition of the same name. Empty for lists too long to compare.
fn in_order<S: Statement>(new: &[S], old: &[S]) -> Vec<(usize, usize)> {
    if new.len().saturating_mul(old.len()) > MAX_PAIRS {
        return Vec::new();
    }
    let names = |list: &[S]| list.iter().map(S::definition).collect::<Vec<_>>();
    let (new_names, old_names) = (names(new), names(old));
    let matches: Vec<Vec<bool>> = new
        .iter()
        .zip(&new_names)
        .map(|(one, name)| {
            old.iter()
                .zip(&old_names)
                .map(|(other, other_name)| match (name, other_name) {
                    (Some(name), Some(other_name)) => name == other_name,
                    (None, None) => one.same(other),
                    _ => false,
                })
                .collect()
        })
        .collect();
    let mut best = vec![vec![0_usize; old.len() + 1]; new.len() + 1];
    for n in (0..new.len()).rev() {
        for o in (0..old.len()).rev() {
            best[n][o] = if matches[n][o] {
                best[n + 1][o + 1] + 1
            } else {
                best[n + 1][o].max(best[n][o + 1])
            };
        }
    }
    let (mut n, mut o, mut pairs) = (0, 0, Vec::new());
    while n < new.len() && o < old.len() {
        if matches[n][o] {
            pairs.push((n, o));
            (n, o) = (n + 1, o + 1);
        } else if best[n + 1][o] >= best[n][o + 1] {
            n += 1;
        } else {
            o += 1;
        }
    }
    pairs
}

impl<'a> Ranges<'a> {
    fn of(source: &'a str) -> Self {
        Self {
            source,
            starts: std::iter::once(0)
                .chain(source.match_indices('\n').map(|(at, _)| at + 1))
                .collect(),
            same: Vec::new(),
            edited: Vec::new(),
            alone: Vec::new(),
        }
    }

    /// The parts of `span` that no list covers belong to the edited statement.
    fn outside<S: Statement>(&mut self, span: (usize, usize), lists: &[Vec<S>]) {
        self.edited.extend(outside(span, lists));
    }

    fn lines(&self) -> BTreeSet<usize> {
        let edited = self.lines_of(&self.edited);
        let mut same = self.lines_of(&self.same);
        same.retain(|line| !edited.contains(line));
        same
    }

    /// A line counts for a range that has more than blanks on it.
    fn lines_of(&self, ranges: &[(usize, usize)]) -> BTreeSet<usize> {
        let mut lines = BTreeSet::new();
        for &(from, to) in ranges {
            let Some(text) = self.source.get(from..to) else {
                continue;
            };
            let mut at = from;
            for part in text.split_inclusive('\n') {
                if !part.trim().is_empty() {
                    lines.insert(self.starts.partition_point(|start| *start <= at));
                }
                at += part.len();
            }
        }
        lines
    }
}

fn outside<S: Statement>(span: (usize, usize), lists: &[Vec<S>]) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let mut from = span.0;
    for list in lists {
        if let (Some(first), Some(last)) = (list.first(), list.last()) {
            parts.push((from, first.span().0));
            from = last.span().1;
        }
    }
    parts.push((from, span.1));
    parts
}

/// Drop the findings in `findings[first..]` that sit on restyled lines only.
/// Returns the kept positions when anything was dropped, so positions held
/// elsewhere can follow.
pub(super) fn drop_restyled_line_findings(
    restyled: &RestyledLines,
    findings: &mut Vec<Finding>,
    first: usize,
) -> Option<Vec<usize>> {
    let quiet: Vec<bool> = findings
        .iter()
        .enumerate()
        .map(|(position, finding)| {
            position >= first
                && match finding.base_line {
                    Some(line) => restyled.old.contains(&line),
                    None => lines_of(finding).all(|line| restyled.new.contains(&line)),
                }
        })
        .collect();
    let speaking = unpaired::look_alikes_that_speak(&restyled.unpaired, findings, &quiet);
    let mut kept = Vec::with_capacity(findings.len());
    let mut position = 0;
    findings.retain(|_| {
        let keep = !quiet[position] || speaking.contains(&position);
        if keep {
            kept.push(position);
        }
        position += 1;
        keep
    });
    (kept.len() < position).then_some(kept)
}

/// The new-side lines of a finding: one can stand for a whole wrapped
/// statement (#21522).
fn lines_of(finding: &Finding) -> std::ops::Range<usize> {
    let line = finding.probe.location.line;
    line..line + finding.probe.expression.lines().count().max(1)
}
