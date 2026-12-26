//! `evidence_stages[].tests` in check goldens written before the field (#13453).
//!
//! The field appears on the reach or observe row of about 750 goldens. Blessing
//! them all in one PR would conflict with every queued fixture PR, and a golden
//! that lands without the field would fail the gate for the next one. So the
//! gate compares the field only where the golden already pins it. A row that
//! lost, gained or changed anything else is still drift, and so is a pinned
//! `tests` that differs or disappears. Bless planning compares exactly, so any
//! later bless writes the field and pins it.
//!
//! `crates/ripr/tests/stage_test_attribution_13453.rs` and the `boundary_gap`
//! golden own the field's content.

const TESTS: &str = ",\"tests\":[";

/// `actual` with `tests` removed from each stage row whose `expected` row has
/// none and is otherwise identical.
pub(super) fn drop_unpinned_stage_tests(expected: &str, actual: &str) -> String {
    let expected_lines: Vec<&str> = expected.split('\n').collect();
    actual
        .split('\n')
        .enumerate()
        .map(|(at, line)| match expected_lines.get(at) {
            Some(pinned) if row_without_tests(line).as_deref() == Some(*pinned) => *pinned,
            _ => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A one-line stage row without its last member, `tests`.
fn row_without_tests(line: &str) -> Option<String> {
    if !line.trim_start().starts_with("{\"stage\":\"") {
        return None;
    }
    let (row, comma) = line.strip_suffix(',').map_or((line, ""), |row| (row, ","));
    let (head, tests) = row.split_once(TESTS)?;
    // An empty array is never written, so it is drift. So is any member the
    // row gained after `tests`.
    let close = array_close(tests)?;
    (close > 0 && &tests[close..] == "]}").then(|| format!("{head}}}{comma}"))
}

/// Where the array that `text` continues ends, reading past nested values and
/// strings.
fn array_close(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            _ if in_string => {}
            b'[' | b'{' => depth += 1,
            b']' if depth == 0 => return Some(at),
            b']' | b'}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
