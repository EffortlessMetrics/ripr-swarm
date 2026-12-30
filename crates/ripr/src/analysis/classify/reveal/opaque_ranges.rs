//! Byte ranges of a text that hold no code: strings, character literals and
//! comments.

use super::{block_comment_end, char_literal_end, lex_strings, rest_at};

/// The ranges, in text order, read front to back: each question starts where
/// the last one ended, so a scan of the whole text costs one pass over the
/// ranges instead of one pass per character.
pub(super) struct OpaqueRanges {
    ranges: Vec<(usize, usize)>,
    next: usize,
    #[cfg(test)]
    steps: usize,
}

impl OpaqueRanges {
    pub(super) fn of(text: &str) -> Self {
        let mut strings = Self::over(
            lex_strings(text)
                .into_iter()
                .map(|(start, end, _)| (start, end))
                .collect(),
        );
        let mut others = Vec::new();
        let mut index = 0usize;
        while index < text.len() {
            if strings.covers(index) {
                index += 1;
                continue;
            }
            let rest = rest_at(text, index);
            let end = if rest.starts_with("//") {
                Some(rest.find('\n').map_or(text.len(), |offset| index + offset))
            } else if rest.starts_with("/*") {
                Some(block_comment_end(text, index))
            } else if rest.starts_with('\'') {
                char_literal_end(text, index)
            } else {
                None
            };
            match end {
                Some(end) => {
                    others.push((index, end));
                    index = end;
                }
                None => index += 1,
            }
        }
        let mut ranges = strings.ranges;
        ranges.extend(others);
        Self::over(ranges)
    }

    fn over(mut ranges: Vec<(usize, usize)>) -> Self {
        ranges.sort_unstable();
        Self {
            ranges,
            next: 0,
            #[cfg(test)]
            steps: 0,
        }
    }

    /// Whether `index` lies in a range. Callers ask with indexes that never
    /// go back.
    pub(super) fn covers(&mut self, index: usize) -> bool {
        while let Some(&(start, end)) = self.ranges.get(self.next) {
            #[cfg(test)]
            {
                self.steps += 1;
            }
            if index < end {
                return index >= start;
            }
            self.next += 1;
        }
        false
    }
}

#[cfg(test)]
mod tests;
