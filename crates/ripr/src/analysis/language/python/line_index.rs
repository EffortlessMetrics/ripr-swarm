//! Per-source line facts shared by the upward guard walks. One changed line
//! used to split, indent-count and triple-quote-scan the whole file before
//! walking a few lines; with hundreds of changed lines in one function that
//! made a diff quadratic in file size (#16443). The last source's facts are
//! kept per analyzer thread and handed out behind an `Rc`, so a walk never
//! holds the cache borrowed while it runs.

use std::cell::RefCell;
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;

/// The `str::lines` of one source, with each line's leading-whitespace count
/// and its triple-quote mask from `scan_triple_quotes`.
pub(super) struct LineIndex {
    source: String,
    ranges: Vec<Range<usize>>,
    indents: Vec<usize>,
    triple: Vec<(bool, bool)>,
}

thread_local! {
    static LAST_INDEX: RefCell<Option<Rc<LineIndex>>> = const { RefCell::new(None) };
    #[cfg(test)]
    pub(super) static LINE_INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The byte offsets on line `number` (0-based) of `source`, its line break
/// included: exactly those with `number` line breaks before them. Comparing
/// a statement's offsets with this range replaces counting the line breaks
/// before each statement (#11738).
pub(super) fn line_offsets(source: &str, number: usize) -> Option<RangeInclusive<usize>> {
    let start = match number.checked_sub(1) {
        None => 0,
        Some(breaks) => source.match_indices('\n').nth(breaks)?.0 + 1,
    };
    let end = source
        .get(start..)?
        .find('\n')
        .map_or(source.len(), |at| start + at);
    Some(start..=end)
}

/// The line facts of `source`, built once per distinct text.
pub(super) fn line_index(source: &str) -> Rc<LineIndex> {
    LAST_INDEX.with_borrow_mut(|last| match last {
        Some(index) if index.source == source => Rc::clone(index),
        _ => Rc::clone(last.insert(Rc::new(LineIndex::new(source)))),
    })
}

impl LineIndex {
    fn new(source: &str) -> Self {
        #[cfg(test)]
        LINE_INDEX_BUILDS.with(|count| count.set(count.get() + 1));
        let mut ranges = Vec::new();
        let mut offset = 0;
        for raw in source.split_inclusive('\n') {
            // `str::lines` drops a trailing `\n` and then one `\r`.
            let line = raw
                .strip_suffix('\n')
                .map_or(raw, |line| line.strip_suffix('\r').unwrap_or(line));
            ranges.push(offset..offset + line.len());
            offset += raw.len();
        }
        let lines: Vec<&str> = ranges
            .iter()
            .map(|range| source.get(range.clone()).unwrap_or_default())
            .collect();
        let indents = lines
            .iter()
            .map(|line| super::guard_activation::leading_whitespace(line))
            .collect();
        let triple = super::guard_activation::scan_triple_quotes(&lines);
        Self {
            source: source.to_owned(),
            ranges,
            indents,
            triple,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.ranges.len()
    }

    /// Line `index` as `str::lines` yields it.
    pub(super) fn line(&self, index: usize) -> Option<&str> {
        self.source.get(self.ranges.get(index)?.clone())
    }

    /// `leading_whitespace` of line `index`.
    pub(super) fn indent(&self, index: usize) -> Option<usize> {
        self.indents.get(index).copied()
    }

    /// Line `index`'s `(masked, starts_in_code)` from `scan_triple_quotes`.
    pub(super) fn triple(&self, index: usize) -> Option<(bool, bool)> {
        self.triple.get(index).copied()
    }
}
