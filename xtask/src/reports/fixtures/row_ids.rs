//! Golden migration for #22376: the finding id on a row of the `Hidden:` block.
//!
//! A row whose line another finding shares now stands alone and ends with
//! `; id: <finding id>`. About two hundred goldens carry the grouped row
//! without the id, so re-blessing them would eject the fixture PRs already
//! queued (#19492). When the golden has no such row, this module folds the
//! rows of the run back into one per file and class before the comparison.
//!
//! Path, lines and class stay compared, and a golden that carries an id is
//! compared as written. A row that names a removed line, or a span without its
//! lines, only loses the id. Check equivalence only, on `human.txt` only.
//!
//! Sweep: delete with `human_compaction` once the old goldens are re-blessed.

use super::hidden_block::{parse_lines, runs};
use std::borrow::Cow;
use std::collections::BTreeSet;

const HEADING: &str = "\nHidden:\n";
const ID: &str = "); id: ";

enum Row<'a> {
    /// `<path>:<lines> (<class>)`, joined with the other rows of its kind.
    Lines(&'a str, BTreeSet<usize>, &'a str),
    /// Any other row, without its id.
    AsWritten(&'a str),
}

/// `actual` with the grouped rows `expected` was blessed with, or unchanged
/// when `expected` already names ids.
pub(super) fn as_blessed<'a>(surface: &str, expected: &str, actual: &'a str) -> Cow<'a, str> {
    if surface != "human.txt" || id_rows(expected) {
        return Cow::Borrowed(actual);
    }
    fold(actual).map_or(Cow::Borrowed(actual), Cow::Owned)
}

fn id_rows(text: &str) -> bool {
    text.split_once(HEADING).is_some_and(|(_, block)| {
        block
            .lines()
            .any(|line| line.starts_with("    - ") && line.contains(ID))
    })
}

fn fold(text: &str) -> Option<String> {
    if !id_rows(text) {
        return None;
    }
    let start = text.find(HEADING)? + HEADING.len();
    let (above, block) = text.split_at_checked(start)?;
    let (count_line, body) = block.split_once('\n')?;
    let rows_len = body
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("    - "))
        .map(str::len)
        .sum::<usize>();
    let (row_text, tail) = body.split_at_checked(rows_len)?;
    let mut rows: Vec<Row<'_>> = Vec::new();
    for line in row_text.lines() {
        let row = parse(line);
        if let Row::Lines(path, lines, class) = &row
            && let Some(known) = rows.iter_mut().find_map(|known| match known {
                Row::Lines(known_path, known_lines, known_class)
                    if known_path == path && known_class == class =>
                {
                    Some(known_lines)
                }
                _ => None,
            })
        {
            known.extend(lines);
            continue;
        }
        rows.push(row);
    }
    let mut out = format!("{above}{count_line}\n");
    for row in &rows {
        match row {
            Row::Lines(path, lines, class) => {
                out.push_str(&format!("    - {path}:{} ({class})\n", runs(lines)?));
            }
            Row::AsWritten(line) => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out.push_str(tail);
    Some(out)
}

fn parse(line: &str) -> Row<'_> {
    let bare = line
        .find(ID)
        .and_then(|end| line.get(..=end))
        .unwrap_or(line);
    let parts = bare
        .strip_prefix("    - ")
        .and_then(|row| row.strip_suffix(')'))
        .and_then(|row| row.rsplit_once(" ("))
        .and_then(|(place, class)| {
            let (path, lines) = place.rsplit_once(':')?;
            Some((path, parse_lines(lines)?, class))
        });
    match parts {
        Some((path, lines, class)) => Row::Lines(path, lines, class),
        None => Row::AsWritten(bare),
    }
}

#[cfg(test)]
mod tests;
