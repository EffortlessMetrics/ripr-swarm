//! Block comments in front of the code of a changed line (#22886).
//!
//! `/* limit */ if (v > 11) return 1;` runs as the line without the comment.
//! Many readers compare a changed line with the line of the file or read its
//! first word, so the comments are blanked once, before any of them runs, in
//! the changed lines and in the file alike. Only what the parser reports as a
//! comment is blanked: the same text in a template string is content.
//!
//! Some readers load the changed file again; [`judged_text`] gives them the
//! same blanked text while a [`Judged`] is alive on the thread.

use super::comment_whitespace_only::{block_comments, reconstruct_old_source};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::domain::Finding;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// The text of each blanked added line, by file and line.
pub(super) type WrittenLines = BTreeMap<(PathBuf, usize), Written>;

pub(super) struct Written {
    text: String,
    judged: String,
}

thread_local! {
    static JUDGED: RefCell<HashMap<PathBuf, String>> = RefCell::new(HashMap::new());
}

/// Keeps the blanked files of one run readable by [`judged_text`].
pub(super) struct Judged;

impl Judged {
    pub(super) fn of(
        root: &Path,
        written: &WrittenLines,
        sources: &HashMap<PathBuf, String>,
    ) -> Self {
        let texts = written
            .keys()
            .filter_map(|(file, _)| Some((root.join(file), sources.get(file)?.clone())))
            .collect();
        JUDGED.with(|judged| judged.replace(texts));
        Self
    }
}

impl Drop for Judged {
    fn drop(&mut self) {
        JUDGED.with(|judged| judged.replace(HashMap::new()));
    }
}

/// The text of a file whose changed lines were blanked, by its full path.
pub(super) fn judged_text(path: &Path) -> Option<String> {
    JUDGED.with(|judged| judged.borrow().get(path).cloned())
}

fn blank_char(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

/// A cheap first look: most changed lines open with no comment.
fn opens_with_comment(line: &ChangedLine) -> bool {
    line.text.trim_start_matches(blank_char).starts_with("/*")
}

/// Blanks the comments in front of the changed lines of `sources`, and gives
/// the changed files with the same lines. A file that does not parse, or that
/// does not hold the changed lines, stays as it is.
pub(super) fn blank<'c>(
    accepted: &[&Path],
    changed_files: &'c [ChangedFile],
    sources: &mut HashMap<PathBuf, String>,
) -> (Cow<'c, [ChangedFile]>, WrittenLines) {
    let mut files = Cow::Borrowed(changed_files);
    let mut written = WrittenLines::new();
    for (index, changed) in changed_files.iter().enumerate() {
        let opens = |lines: &[ChangedLine]| lines.iter().any(opens_with_comment);
        if !accepted.contains(&changed.path.as_path())
            || !(opens(&changed.added_lines) || opens(&changed.removed_lines))
        {
            continue;
        }
        let Some(source) = sources.get_mut(&changed.path) else {
            continue;
        };
        let Some(old) =
            reconstruct_old_source(source, &changed.added_lines, &changed.removed_lines)
        else {
            continue;
        };
        let (Some(new_edits), Some(old_edits)) = (
            edits(&changed.path, source, &changed.added_lines),
            edits(&changed.path, &old, &changed.removed_lines),
        ) else {
            continue;
        };
        let Some(file) = files.to_mut().get_mut(index) else {
            continue;
        };
        for line in &mut file.removed_lines {
            if let Some(edit) = old_edits.get(&line.line) {
                line.text.clone_from(&edit.text);
            }
        }
        for line in &mut file.added_lines {
            if let Some(edit) = new_edits.get(&line.line) {
                source.replace_range(edit.start..edit.start + edit.text.len(), &edit.text);
                let text = std::mem::replace(&mut line.text, edit.text.clone());
                let judged = edit.text.clone();
                written.insert((changed.path.clone(), line.line), Written { text, judged });
            }
        }
    }
    (files, written)
}

/// A line of a file with its first comments blanked.
struct Edit {
    start: usize,
    text: String,
}

/// The edits of the `changed` lines of `source`, by line. The text keeps its
/// length in bytes, so nothing else in the file moves. `None` when `source`
/// does not parse.
fn edits(file: &Path, source: &str, changed: &[ChangedLine]) -> Option<BTreeMap<usize, Edit>> {
    let mut found = BTreeMap::new();
    let lines: std::collections::BTreeSet<usize> = changed
        .iter()
        .filter(|line| opens_with_comment(line))
        .map(|line| line.line)
        .collect();
    if lines.is_empty() {
        return Some(found);
    }
    let comments: HashMap<usize, usize> = block_comments(file, source)?
        .into_iter()
        .map(|comment| (comment.start, comment.end))
        .collect();
    let mut start = 0;
    for (index, line) in source.split_inclusive('\n').enumerate() {
        if lines.contains(&(index + 1)) {
            let text = line.trim_end_matches(['\r', '\n']);
            let end = |at| comments.get(&(start + at)).map(|end| end - start);
            if let Some(text) = without_first_comments(text, end) {
                found.insert(index + 1, Edit { start, text });
            }
        }
        start += line.len();
    }
    Some(found)
}

/// `line` with spaces in place of its first comments, and its code in the
/// first column when the comments start there. `None` when it opens with none, or holds nothing else.
fn without_first_comments(
    line: &str,
    comment_end: impl Fn(usize) -> Option<usize>,
) -> Option<String> {
    let next = |at: usize| {
        let rest = line.get(at..)?;
        Some(line.len() - rest.trim_start_matches(blank_char).len())
    };
    let first = next(0)?;
    let mut code = first;
    while let Some(end) = comment_end(code) {
        code = next(end)?;
    }
    if code == first || code == line.len() {
        return None;
    }
    let code = line.get(code..)?;
    let mut text: String = line.get(..first)?.replace('\u{feff}', "");
    let blank = " ".repeat(line.len() - text.len() - code.len());
    // Some readers take a declaration in the first column for one of the
    // module, so such code stays in that column and the spaces go behind it,
    // where they would join a string that runs on to the next line. Other
    // readers want the line to end with the code, so indented code keeps its
    // place and only its indentation grows.
    let runs_on = code.contains('`') || code.trim_end().ends_with('\\');
    let parts = if text.is_empty() && !runs_on {
        [code, blank.as_str()]
    } else {
        [blank.as_str(), code]
    };
    text.extend(parts);
    Some(text)
}

/// Gives each finding whose expression is a blanked line the line as written.
pub(super) fn show_as_written(findings: &mut [Finding], written: &WrittenLines) {
    if written.is_empty() {
        return;
    }
    for finding in findings {
        let probe = &mut finding.probe;
        let at = (probe.location.file.clone(), probe.location.line);
        if let Some(line) = written.get(&at)
            && probe.expression == line.judged
        {
            probe.expression.clone_from(&line.text);
        }
    }
}
