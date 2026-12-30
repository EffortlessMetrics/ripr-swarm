//! Human wording for suggested assertions that still carry `/* ... */`
//! placeholders (#9244 item 3).
//!
//! Labelled as a ready assertion they read like unfilled template text. A
//! shape with a placeholder names itself a shape and says what to do with
//! it; any other assertion text keeps its existing label and gets no note.

/// Instruction printed under a placeholder assertion so a newcomer does not
/// paste the comments as if they were values.
pub(crate) const FILL_IN_NOTE: &str = "replace each /* ... */ comment with a real value from your test before using it; the expected value is what the change is meant to produce; if the code produces something else, report it instead of asserting it";

/// Note printed under a drafted concrete assertion: the values come from
/// ripr's static model of the current behavior, not from a run, so the
/// draft must not read as a verified assertion. An agent that pastes it passes
/// its test even when the change is wrong, so the note also says what to do
/// then (#20774). Every surface that shows the draft keeps it verbatim.
pub(crate) const DRAFTED_ASSERTION_NOTE: &str = "drafted from the current behavior; ripr has not run or verified anything; if the change is not meant to give this value, stop and report it";

pub(crate) fn has_placeholders(text: &str) -> bool {
    text.contains("/*") && text.contains("*/")
}

/// Pilot-terminal form: `assertion shape:` plus the fill-in note when the
/// text carries placeholders; otherwise `assertion:` with no note.
pub(crate) fn push_terminal_assertion(out: &mut String, indent: &str, shape: &str) {
    if has_placeholders(shape) {
        out.push_str(indent);
        out.push_str("assertion shape: ");
        out.push_str(shape);
        out.push('\n');
        out.push_str(indent);
        out.push_str("  (");
        out.push_str(FILL_IN_NOTE);
        out.push_str(")\n");
    } else {
        out.push_str(indent);
        out.push_str("assertion: ");
        out.push_str(shape);
        out.push('\n');
    }
}

/// Terminal assertion block with drafted honesty: a drafted assertion keeps
/// the `assertion shape:` label (it is not a verified assertion) and adds
/// the drafted note; when it still carries a placeholder the fill-in note
/// precedes it. Non-drafted shapes keep [`push_terminal_assertion`].
pub(crate) fn push_drafted_terminal_assertion(
    out: &mut String,
    indent: &str,
    shape: &str,
    drafted: bool,
) {
    if !drafted {
        push_terminal_assertion(out, indent, shape);
        return;
    }
    out.push_str(indent);
    out.push_str("assertion shape: ");
    out.push_str(shape);
    out.push('\n');
    if has_placeholders(shape) {
        out.push_str(indent);
        out.push_str("  (");
        out.push_str(FILL_IN_NOTE);
        out.push_str(")\n");
    }
    out.push_str(indent);
    out.push_str("  (");
    out.push_str(DRAFTED_ASSERTION_NOTE);
    out.push_str(")\n");
}

/// The one note for an assertion that names a value: how to fill in a
/// placeholder, or what a drafted literal is. `None` for any other text.
pub(crate) fn assertion_note(text: &str, drafted: bool) -> Option<&'static str> {
    if has_placeholders(text) {
        Some(FILL_IN_NOTE)
    } else {
        drafted.then_some(DRAFTED_ASSERTION_NOTE)
    }
}

/// Append a parenthetical fill-in note when `text` carries `/* ... */`.
pub(crate) fn push_fill_in_note(out: &mut String, indent: &str, text: &str) {
    if let Some(line) = fill_in_note_line(indent, text) {
        out.push_str(&line);
        out.push('\n');
    }
}

/// Same note as a vector line for Markdown and CLI summaries that already
/// printed the assertion on the previous line.
pub(crate) fn fill_in_note_line(indent: &str, text: &str) -> Option<String> {
    has_placeholders(text).then(|| format!("{indent}({FILL_IN_NOTE})"))
}

#[cfg(test)]
mod tests;
