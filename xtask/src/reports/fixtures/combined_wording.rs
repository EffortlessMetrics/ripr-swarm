//! Golden migration for the combined wording PR (#20800): the parts of its
//! eight changes that no plain, line, split or inserted-line rule can say.
//!
//! The plain entries for its fixed texts are in `wording_migrations.rs`. This
//! module reads an old human golden the way the new output is written and then
//! compares the two one paragraph at a time. A paragraph is one line, or a
//! labelled line (`  Next step: ...`) with its wrapped four-space lines. Every
//! paragraph must be identical, or be explained by one of these rules:
//!
//! - Wrap (#17342): a plain entry whose text wraps over several lines is
//!   applied to the joined paragraph. The new wrap position is then not
//!   compared. A paragraph whose words did not change must keep its wrap.
//! - Hidden rows (#20248): a reason the old row cut with `…` prints whole, and
//!   a gap row may name its test file. All text before `; reason: ` and the
//!   reason up to the cut must match.
//! - Gap id line (#17796): a TypeScript preview finding prints its gap id. The
//!   line is accepted only at its place and only with an id the same golden
//!   already prints in a finding id, so a wrong id is drift.
//! - Withheld stub (#19534): the stub block is gone only from directly below
//!   the line that says `ripr repair` has no gap to start from.
//!
//! Like every migration this is check equivalence only, on `human.txt` and
//! `human-full.txt`. Limits, until a sweep re-blesses the old goldens: such a
//! golden does not pin the text after a `…` cut, a row's test-file note, or
//! that the gap id line is printed at all. The fixtures #20800 re-blesses pin
//! all three. Sweep: delete this module with the plain entries of #20800.

use super::wording_migrations::{LineMigration, WordingMigration, line_rule_matches, migrate_with};

const GAP_ID_PREFIX: &str = "gap:typescript:typescript_preview:";
const PREVIEW_ID_MARK: &str = ":typescript_preview:";
const NO_GAP_TO_START_FROM: &str = "  no repair start offered: `ripr check` reads a gap or limit for this change, but `ripr repair` ";
const NO_GAP_TO_START_FROM_TAIL: &str = "so it has no gap to start from";
const STUB_HEADERS: [&str; 2] = [
    "Write a test for it:",
    "If no existing test covers it, start one:",
];
const NO_STUB_LINE: &str = "No test stub here: ";
const ROW_REASON: &str = "; reason: ";
const SAME_AS_ABOVE: &str = "same as above";
const TEST_FILE_NOTE: &str = "; test file: ";

/// Whether the old `expected` golden and the new `actual` output differ only
/// by the combined wording changes. `expected` has already been through the
/// whole-text rules (#17363, #20589) that apply to it.
pub(super) fn matches(
    entries: &[WordingMigration],
    line_rules: &[LineMigration],
    surface: &str,
    expected: &str,
    actual: &str,
) -> bool {
    if !matches!(surface, "human.txt" | "human-full.txt") {
        return false;
    }
    let expected_lines = without_withheld_stub(expected.split('\n').collect());
    let actual_lines = without_admitted_gap_ids(expected, actual.split('\n').collect());
    let old = paragraphs(&expected_lines);
    let new = paragraphs(&actual_lines);
    if old.len() != new.len() {
        return false;
    }
    let mut rows = RowReasons::default();
    old.iter()
        .zip(&new)
        .all(|(old, new)| paragraph_matches(entries, line_rules, &mut rows, old, new))
}

fn paragraph_matches(
    entries: &[WordingMigration],
    line_rules: &[LineMigration],
    rows: &mut RowReasons,
    old: &[&str],
    new: &[&str],
) -> bool {
    if let ([old_row], [new_row]) = (old, new)
        && let Some(matched) = rows.row_matches(entries, old_row, new_row)
    {
        return matched;
    }
    if old == new {
        return true;
    }
    let (old_text, new_text) = (joined(old), joined(new));
    reworded(entries, &old_text, |text| text == new_text)
        || line_rules
            .iter()
            .any(|rule| line_rule_matches(rule, &old_text, &new_text))
}

/// The text of one paragraph without its wrap.
fn joined(lines: &[&str]) -> String {
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index == 0 {
            text.push_str(line);
        } else {
            text.push(' ');
            text.push_str(line.trim_start());
        }
    }
    text
}

fn paragraphs<'a>(lines: &'a [&'a str]) -> Vec<&'a [&'a str]> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        let mut end = start + 1;
        if opens_field(lines[start]) {
            while lines.get(end).is_some_and(|line| continues_field(line)) {
                end += 1;
            }
        }
        out.push(&lines[start..end]);
        start = end;
    }
    out
}

/// `  Label: text` or `  Label — text`, indented by exactly two spaces.
fn opens_field(line: &str) -> bool {
    line.strip_prefix("  ")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
        && (line.contains(": ") || line.contains(" — "))
}

/// A wrapped line of a field: exactly four spaces, and no list bullet.
fn continues_field(line: &str) -> bool {
    line.strip_prefix("    ")
        .is_some_and(|rest| !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with("- "))
}

/// `expected` without a stub block (or a `No test stub here` line) that sits
/// directly under the line saying repair has no gap to start from.
fn without_withheld_stub(lines: Vec<&str>) -> Vec<&str> {
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let refused = kept.last().is_some_and(|previous| {
            previous.starts_with(NO_GAP_TO_START_FROM) && {
                // The advice that follows is compared with the line itself.
                previous.contains(NO_GAP_TO_START_FROM_TAIL)
            }
        });
        if refused && line.starts_with(NO_STUB_LINE) {
            index += 1;
            continue;
        }
        if refused && STUB_HEADERS.contains(&line) {
            index += 1;
            while lines.get(index).is_some_and(|next| next.starts_with("  ")) {
                index += 1;
            }
            continue;
        }
        kept.push(line);
        index += 1;
    }
    kept
}

/// `actual` without each gap id line the golden can vouch for. A golden that
/// already prints a gap id line for a TypeScript preview finding was written
/// after the change, so nothing is dropped and the lines stay pinned.
fn without_admitted_gap_ids<'a>(expected: &str, lines: Vec<&'a str>) -> Vec<&'a str> {
    if expected.split('\n').any(|line| gap_id(line).is_some()) {
        return lines;
    }
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let in_place = match line.trim_start().as_bytes().first() {
            Some(b'G') => lines
                .get(index + 1)
                .is_some_and(|next| next.starts_with("  Changed behavior: ")),
            _ => index
                .checked_sub(1)
                .is_some_and(|previous| lines[previous].starts_with("  owner:  ")),
        };
        let vouched =
            gap_id(line).is_some_and(|id| in_place && names_preview_finding(expected, id));
        if !vouched {
            kept.push(line);
        }
    }
    kept
}

/// The hash of a TypeScript preview gap id line, on either human surface.
fn gap_id(line: &str) -> Option<&str> {
    let rest = line
        .strip_prefix("  Gap ID (for scripts): ")
        .or_else(|| line.strip_prefix("  gap id (for scripts): "))?;
    let hash = rest.strip_prefix(GAP_ID_PREFIX)?;
    (!hash.is_empty() && hash.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(hash)
}

/// Whether `golden` prints a finding id that ends in exactly this hash.
fn names_preview_finding(golden: &str, hash: &str) -> bool {
    golden.split(PREVIEW_ID_MARK).skip(1).any(|rest| {
        rest.strip_prefix(hash)
            .is_some_and(|after| !after.starts_with(|c: char| c.is_ascii_alphanumeric()))
    })
}

/// The reason each side last printed, so `same as above` can be read.
#[derive(Default)]
struct RowReasons {
    old: String,
    new: String,
}

impl RowReasons {
    /// `None` when the pair is not a pair of `Hidden:` rows.
    fn row_matches(&mut self, entries: &[WordingMigration], old: &str, new: &str) -> Option<bool> {
        let (old_head, old_tail) = hidden_row(old)?;
        let (new_head, new_tail) = hidden_row(new)?;
        let (new_reason, note) = split_note(new_tail);
        let old_reason = resolve(old_tail, &self.old);
        let new_reason = resolve(new_reason, &self.new);
        let matched = old == new
            || (old_head == new_head
                && note_is_well_formed(note)
                && reason_matches(entries, &old_reason, &new_reason, !note.is_empty()));
        self.old = old_reason;
        self.new = new_reason;
        Some(matched)
    }
}

/// `    - <place> (...); kind: <kind>; reason: <tail>`.
fn hidden_row(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix("    - ")?;
    let (head, tail) = line.split_once(ROW_REASON)?;
    (head.contains("; kind: ") || head.contains(" changed behaviors")).then_some((head, tail))
}

fn resolve(reason: &str, previous: &str) -> String {
    match reason.strip_prefix(SAME_AS_ABOVE) {
        Some(rest) => format!("{previous}{rest}"),
        None => reason.to_string(),
    }
}

fn split_note(tail: &str) -> (&str, &str) {
    match tail.rfind(TEST_FILE_NOTE) {
        Some(at) => tail.split_at(at),
        None => (tail, ""),
    }
}

/// Empty, or `; test file: <path>` with one of the producer's two hedges.
fn note_is_well_formed(note: &str) -> bool {
    let Some(rest) = note.strip_prefix(TEST_FILE_NOTE) else {
        return note.is_empty();
    };
    let path = rest
        .strip_suffix(" (no call path found)")
        .or_else(|| rest.strip_suffix(" (test reach not confirmed)"))
        .unwrap_or(rest);
    !path.is_empty() && !path.contains(char::is_whitespace)
}

fn reason_matches(entries: &[WordingMigration], old: &str, new: &str, noted: bool) -> bool {
    let same = |old: &str| {
        old == new
            // A note follows mid-line, so the reason's own period goes.
            || (noted && old.strip_suffix('.') == Some(new))
            || old
                .strip_suffix('…')
                .is_some_and(|kept| kept.len() >= 24 && new.len() > kept.len() && new.starts_with(kept))
    };
    same(old) || reworded(entries, old, same)
}

/// Whether applying the entries in order to one paragraph reaches a text that
/// `accepts`. It may stop after any entry: some outputs print the old text of
/// a later entry for another reason (#18347), and each step is a listed one.
fn reworded(entries: &[WordingMigration], old: &str, accepts: impl Fn(&str) -> bool) -> bool {
    let mut text = old.to_string();
    entries.iter().any(|entry| {
        migrate_with(std::slice::from_ref(entry), &text).is_some_and(|next| {
            text = next;
            accepts(&text)
        })
    })
}

#[cfg(test)]
mod tests;
