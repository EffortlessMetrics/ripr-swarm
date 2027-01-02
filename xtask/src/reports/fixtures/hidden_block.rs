//! Golden migration for #21212: the compact `Hidden:` block.
//!
//! The block used to print one row per finding or function with its kind and
//! reason. It now names the other possible gaps by file and class and counts
//! the rest. This module rewrites an old golden's block from the facts its own
//! rows state: path, lines, class, currentness and count. A block it cannot
//! rebuild exactly (a capped list, a row with a test id, a line span without
//! its lines, or more rows than the renderer lists) is left as written and
//! still reads as drift. Check equivalence only, on `human.txt` only.
//!
//! A run with only removed code has no such block to rebuild. Its rows go when
//! the `Removed code` block above names every one of them (#20589).
//!
//! Sweep: delete with `human_compaction` once the old goldens are re-blessed.

use std::collections::BTreeSet;

const CLASSES: &str = "  Hidden classes:";
const HINT: &str = "  For the reason behind a row: run the `explain` command above with FILE:LINE in place of the finding id";
const REMOVED_CODE: &str =
    "\n  Removed code (static evidence on the old lines, not a test result):\n";
const ROWS_LISTED: usize = 5;
const RUNS_LISTED: usize = 12;

struct Row<'a> {
    path: &'a str,
    lines: BTreeSet<usize>,
    class: &'a str,
    old_code: bool,
    unresolved: bool,
    count: usize,
}

/// `text` with its `Hidden:` block in the compact form, or `None` when the
/// block is absent, already compact or cannot be rebuilt.
pub(super) fn compact(text: &str) -> Option<String> {
    let start = text.find("\nHidden:\n")? + "\nHidden:\n".len();
    let (count_line, body) = text.get(start..)?.split_once('\n')?;
    if !count_line.contains("lower-priority") {
        return without_removed_rows(text.get(..start)?, count_line, body);
    }
    let rows_len = body
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("    - "))
        .map(str::len)
        .sum::<usize>();
    let (row_text, rest) = body.split_at_checked(rows_len)?;
    let rows = row_text.lines().map(parse).collect::<Option<Vec<_>>>()?;
    // The count line's first number is every omitted finding. Rows that name
    // fewer belong to a capped list, whose rest only a sentence describes.
    let omitted: usize = count_line.split_whitespace().next()?.parse().ok()?;
    if rows.iter().map(|row| row.count).sum::<usize>() != omitted {
        return None;
    }
    let rest = rest.strip_prefix(CLASSES)?.strip_prefix('\n')?;
    let gloss_len = rest
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("    "))
        .map(str::len)
        .sum::<usize>();
    let (gloss, tail) = rest.split_at_checked(gloss_len)?;
    let commands_shown = text.get(..start)?.contains("\n  ripr explain ");
    let block = render(&rows, gloss, commands_shown)?;
    Some(format!("{}{count_line}\n{block}{tail}", text.get(..start)?))
}

/// The `Hidden:` block of a run with only removed code without its rows and
/// their glossary, when `above` names each row's old line and kind under
/// `Removed code`. A capped `Removed code` block names only some lines, so its
/// rows stay.
fn without_removed_rows(above: &str, count_line: &str, body: &str) -> Option<String> {
    let (_, listed) = above.split_once(REMOVED_CODE)?;
    let named: Vec<&str> = listed
        .lines()
        .take_while(|line| line.starts_with("    - "))
        .collect();
    if named.iter().any(|line| line.contains(" more: rerun with ")) {
        return None;
    }
    let rows_len = body
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("    - "))
        .map(str::len)
        .sum::<usize>();
    let (rows, rest) = body.split_at_checked(rows_len)?;
    let all_named = !rows.is_empty()
        && rows.lines().all(|row| {
            removed_row(row).is_some_and(|(place, kind)| {
                named.iter().any(|line| {
                    line.starts_with(place) && line.contains(&format!(" (kind: {kind}): "))
                })
            })
        });
    if !all_named {
        return None;
    }
    let gloss = rest.strip_prefix(CLASSES)?.strip_prefix('\n')?;
    let gloss_len = gloss
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("    "))
        .map(str::len)
        .sum::<usize>();
    let tail = gloss.get(gloss_len..)?;
    Some(format!("{above}{count_line}\n{tail}"))
}

/// `    - <path> (old line N) ` and the kind of a row on one removed line.
fn removed_row(row: &str) -> Option<(&str, &str)> {
    let (head, detail) = row.split_once("; kind: ")?;
    let place_end = head.rfind(" (")? + 1;
    let place = head.get(..place_end)?;
    let kind = detail.split_once("; ")?.0;
    (place.contains(" (old line ") && place.ends_with(") ")).then_some((place, kind))
}

fn parse(line: &str) -> Option<Row<'_>> {
    let (line, repeat) = match line
        .strip_suffix(')')
        .and_then(|text| text.rsplit_once(" (x"))
    {
        Some((text, count)) if count.parse::<usize>().is_ok() => (text, count.parse().ok()?),
        _ => (line, 1),
    };
    let (head, detail) = line.strip_prefix("    - ")?.split_once("; ")?;
    let (place, label) = head.strip_suffix(')')?.rsplit_once(" (")?;
    let count = if detail.starts_with("kind: ") {
        repeat
    } else {
        detail.split_once(" changed behaviors")?.0.parse().ok()?
    };
    let (class, currentness) = match label.split_once(", ") {
        Some((class, currentness)) => (class, currentness),
        None => (label, ""),
    };
    let (path, lines) = if let Some((path, _)) = place.split_once(" (old line ") {
        // A removed line is only counted, unless its row reads as a gap on
        // current code, which this text cannot place.
        if currentness.is_empty() {
            return None;
        }
        (path, BTreeSet::new())
    } else {
        let (path, lines) = place.rsplit_once(':')?;
        (path, parse_lines(lines)?)
    };
    Some(Row {
        path,
        lines,
        class,
        old_code: currentness == "base-side",
        unresolved: match currentness {
            "" | "base-side" => false,
            "unresolved currentness" => true,
            _ => return None,
        },
        count,
    })
}

pub(super) fn parse_lines(text: &str) -> Option<BTreeSet<usize>> {
    let mut lines = BTreeSet::new();
    for run in text.split(", ") {
        let (first, last) = run.split_once('-').unwrap_or((run, run));
        lines.extend(first.parse::<usize>().ok()?..=last.parse::<usize>().ok()?);
    }
    Some(lines)
}

fn render(rows: &[Row<'_>], gloss: &str, commands_shown: bool) -> Option<String> {
    let mut out = String::new();
    let mut listed = 0;
    for class in ["unrevealed", "weak", "no path"] {
        let mut files: Vec<(&str, BTreeSet<usize>)> = Vec::new();
        for row in rows
            .iter()
            .filter(|row| row.class == class && !row.old_code && !row.unresolved)
        {
            match files.iter_mut().find(|(path, _)| *path == row.path) {
                Some((_, lines)) => lines.extend(&row.lines),
                None => files.push((row.path, row.lines.clone())),
            }
        }
        for (path, lines) in files {
            out.push_str(&format!("    - {path}:{} ({class})\n", runs(&lines)?));
            listed += 1;
        }
    }
    if listed > ROWS_LISTED {
        return None;
    }
    if listed > 0 && commands_shown {
        out.push_str(HINT);
        out.push('\n');
    }
    let count = |wanted: &dyn Fn(&Row<'_>) -> bool| -> usize {
        rows.iter()
            .filter(|row| wanted(row))
            .map(|row| row.count)
            .sum()
    };
    let current = |row: &Row<'_>| !row.old_code && !row.unresolved;
    let rest: Vec<String> = [
        (
            count(&|row| current(row) && row.class.starts_with("unknown")),
            "ripr could not judge",
        ),
        (
            count(&|row| current(row) && row.class == "exposed"),
            "the tests appear to notice",
        ),
        (
            count(&|row| row.old_code),
            "in old code (not an edit target)",
        ),
        (
            count(&|row| row.unresolved),
            "ripr could not tie to current code",
        ),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, words)| format!("{count} {words}"))
    .collect();
    if !rest.is_empty() {
        out.push_str(&format!("  Not listed: {}\n", rest.join(", ")));
    }
    let kept: String = gloss
        .split_inclusive('\n')
        .filter(|line| {
            line.trim_start()
                .split_once(" = ")
                .is_some_and(|(class, _)| {
                    rows.iter().any(|row| {
                        row.class == class
                            && current(row)
                            && matches!(class, "unrevealed" | "weak" | "no path")
                    })
                })
        })
        .collect();
    if !kept.is_empty() {
        out.push_str(&format!("{CLASSES}\n{kept}"));
    }
    Some(out)
}

pub(super) fn runs(lines: &BTreeSet<usize>) -> Option<String> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for &line in lines {
        match runs.last_mut() {
            Some((_, end)) if *end + 1 == line => *end = line,
            _ => runs.push((line, line)),
        }
    }
    (runs.len() <= RUNS_LISTED).then(|| {
        runs.iter()
            .map(|(start, end)| {
                if start == end {
                    start.to_string()
                } else {
                    format!("{start}-{end}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    })
}

#[cfg(test)]
mod tests;
