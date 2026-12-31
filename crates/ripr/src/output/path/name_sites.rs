//! Where a finished human text quotes a file name that holds a line break
//! (#17514), found in one pass over the text and one over the names.
//!
//! A file name is chosen by whoever wrote the repository and can spell ripr's
//! own wording across two rows, so a name is respelled only where it stands as
//! a name (delimited on both sides) and reads as a file (text before its first
//! break, an extension on its last line). The work is bounded by the text and
//! the names, not by their product: the text is indexed once, and each name
//! is compared only at the places whose line already ends like its first line.

use std::path::Path;

use super::prose_path_text;

/// Bytes compared while confirming names against one text. Past it the
/// remaining names are left as the text spells them.
const COMPARE_BUDGET: usize = 64 * 1024 * 1024;

const OPENS_A_NAME: &str = "`'\"([=:/";
const CLOSES_A_NAME: &str = "`'\")],;:";

const HASH_SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// One step of a hash taken from a line break backwards, so every start on a
/// line is hashed in a single pass over that line.
fn hash_step(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
}

/// The places in one text where a name could start before a line break, and
/// the names confirmed there.
pub(crate) struct NameSites<'t> {
    text: &'t str,
    /// `(hash, length, break offset)` of the text between each possible name
    /// start and the line break that ends its line, sorted.
    sites: Vec<(u64, usize, usize)>,
    /// Byte ranges of `text` that spell a noted name.
    found: Vec<(usize, usize)>,
    budget: usize,
}

impl<'t> NameSites<'t> {
    pub(crate) fn in_text(text: &'t str) -> Self {
        let bytes = text.as_bytes();
        let mut sites = Vec::new();
        let mut starts = Vec::new();
        let mut line_start = 0;
        for (at, _) in text.match_indices(['\n', '\r']) {
            // A name starts at the head of the line or after a delimiter.
            starts.clear();
            let mut opens = true;
            for (offset, character) in text[line_start..at].char_indices() {
                if opens {
                    starts.push(line_start + offset);
                }
                opens = character.is_whitespace() || OPENS_A_NAME.contains(character);
            }
            let mut hash = HASH_SEED;
            for start in (line_start..at).rev() {
                hash = hash_step(hash, bytes[start]);
                if starts.last() == Some(&start) {
                    starts.pop();
                    sites.push((hash, at - start, at));
                }
            }
            line_start = at + 1;
        }
        sites.sort_unstable();
        Self {
            text,
            sites,
            found: Vec::new(),
            budget: COMPARE_BUDGET,
        }
    }

    /// False when no line of the text could hold the start of such a name.
    pub(crate) fn any(&self) -> bool {
        !self.sites.is_empty()
    }

    /// Notes `path` (`/`-separated) under every spelling a report prints: the
    /// path from each of its directories, each part on its own, and the
    /// stable spelling of those.
    pub(crate) fn note_path(&mut self, path: &str) {
        if !path.contains(['\n', '\r']) {
            return;
        }
        self.note_spelling(path);
        let stable = crate::analysis::stable_path_text(Path::new(path));
        if stable != path {
            self.note_spelling(&stable);
        }
    }

    fn note_spelling(&mut self, path: &str) {
        let bytes = path.as_bytes();
        let mut line_start = 0;
        for (at, _) in path.match_indices(['\n', '\r']) {
            let mut hash = HASH_SEED;
            for start in (line_start..at).rev() {
                hash = hash_step(hash, bytes[start]);
                if start == 0 || bytes[start - 1] == b'/' {
                    self.confirm(path, start, at, hash);
                }
            }
            line_start = at + 1;
        }
    }

    /// Records where the text spells `path[start..]`, or the one part that
    /// begins there, given the hash of its first line `path[start..first_break]`.
    fn confirm(&mut self, path: &str, start: usize, first_break: usize, hash: u64) {
        let first_line = first_break - start;
        let key = (hash, first_line);
        let from = self
            .sites
            .partition_point(|&(hash, length, _)| (hash, length) < key);
        let breaks: Vec<usize> = self.sites[from..]
            .iter()
            .take_while(|&&(hash, length, _)| (hash, length) == key)
            .map(|&(_, _, at)| at)
            .collect();
        // With only whitespace before its first break a name also matches
        // the break between two of the text's own rows.
        if breaks.is_empty() || path[start..first_break].trim().is_empty() {
            return;
        }
        let whole = &path[start..];
        let part = whole
            .split('/')
            .next()
            .filter(|part| part.len() > first_line && part.len() < whole.len());
        let spellings = [Some(whole), part];
        for at in breaks {
            let begin = at - first_line;
            for spelling in spellings.into_iter().flatten() {
                if !reads_as_a_file(spelling) {
                    continue;
                }
                let Some(left) = self.budget.checked_sub(spelling.len()) else {
                    self.budget = 0;
                    return;
                };
                self.budget = left;
                let end = begin + spelling.len();
                let spelled = self.text.as_bytes().get(begin..end) == Some(spelling.as_bytes());
                let closes = spelled
                    && self.text[end..].chars().next().is_none_or(|character| {
                        character.is_whitespace() || CLOSES_A_NAME.contains(character)
                    });
                if closes {
                    self.found.push((begin, end));
                }
            }
        }
    }

    /// The text with every confirmed name spelled on one line.
    pub(crate) fn kept_on_one_line(mut self) -> String {
        self.found.sort_unstable();
        let mut kept = String::with_capacity(self.text.len());
        let mut copied = 0;
        let mut ranges = self.found.into_iter().peekable();
        while let Some((start, mut end)) = ranges.next() {
            // Names that overlap are one stretch of name text.
            while let Some(&(_, next_end)) = ranges.peek().filter(|(next, _)| *next < end) {
                end = end.max(next_end);
                ranges.next();
            }
            kept.push_str(&self.text[copied..start]);
            kept.push_str(&prose_path_text(&self.text[start..end]));
            copied = end;
        }
        kept.push_str(&self.text[copied..]);
        kept
    }
}

/// The last line of the spelling ends in a file extension.
fn reads_as_a_file(spelling: &str) -> bool {
    let last = spelling.rsplit(['\n', '\r']).next().unwrap_or_default();
    last.rsplit_once('.').is_some_and(|(_, extension)| {
        (1..=8).contains(&extension.len()) && extension.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}
