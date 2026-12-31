//! #21997 (RIPR-SPEC-0001): re-pairs the unchanged end of an edited function.
//!
//! A diff only has to be short, so when new code is appended after an edited
//! function Git may match the function's old last lines (`}`, or `Ok(())` and
//! `}`) with the same text at the end of the appended code. The function's
//! own end then reads as added:
//!
//! ```text
//!      pub fn scaled(&self) -> u64 {
//! -        self.0 * 2
//! +        self.0 * 3
//! +    }                 <- the method's own unchanged end
//! +}
//! +#[cfg(test)]
//! +mod tests {
//! +    fn scales() {
//! +        assert_eq!(V(2).scaled(), 6);
//!      }                 <- the test's end, matched with the method's old end
//!  }
//! ```
//!
//! [`realigned`] swaps such a match: the function's end becomes the unchanged
//! text and the appended lines become the added ones. The result describes the
//! same two files with exactly as many added and removed lines, so it is a
//! diff Git could equally have printed, and nothing is dropped: the appended
//! lines are read as added code like the rest of their item.
//!
//! The swap needs the whole rest of the old function to be the end that is
//! moved. A statement deleted just before the end can hide behind the same
//! statement in the appended test (`log();` in both), and then the added `}`
//! is the only sign of the deletion. Such a function is left as Git showed it,
//! and so is one whose old text belongs to a function that now stands elsewhere.

use crate::analysis::committed_source::read_source_bytes;
use crate::analysis::diff::{ChangedFile, reconstruct_old_lines_with_origins};
use crate::analysis::facts::FunctionFact;
use crate::analysis::route;
use crate::analysis::rust_index::{RustIndex, find_file_facts};
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use crate::domain::LanguageId;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

/// One line both files hold, as 1-based line numbers.
#[derive(Clone, Copy)]
struct Unchanged {
    old: usize,
    new: usize,
}

/// `changed` with every edited function's unchanged end read as unchanged, or
/// `changed` itself when no function end was matched elsewhere, or when either
/// file cannot be read exactly.
pub(crate) fn realigned<'a>(changed: &'a ChangedFile, index: &RustIndex) -> Cow<'a, ChangedFile> {
    realign(changed, index).map_or(Cow::Borrowed(changed), Cow::Owned)
}

/// [`realigned`] for a reader that ranks changed lines without a Rust index
/// (`ripr pilot`, `ripr agent brief`), so they name the lines `ripr check`
/// reads as changed (#16230). The file is read and parsed only when the diff
/// adds a line that can end a function. A source that is not the one the diff
/// describes leaves the diff as it is.
pub(crate) fn realigned_in_tree<'a>(root: &Path, changed: &'a ChangedFile) -> Cow<'a, ChangedFile> {
    let read = || {
        if route(&changed.path) != Some(LanguageId::Rust)
            || !changed
                .path
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            || !changed
                .added_lines
                .iter()
                .any(|line| line.text.contains('}'))
        {
            return None;
        }
        let source = read_source_bytes(root, &changed.path).ok()??;
        let facts = RaRustSyntaxAdapter
            .summarize_file(&changed.path, std::str::from_utf8(&source).ok()?)
            .ok()?;
        realign_in(
            changed,
            &facts.functions.iter().collect::<Vec<_>>(),
            &facts.source,
            facts.used_lexical_fallback,
        )
    };
    read().map_or(Cow::Borrowed(changed), Cow::Owned)
}

fn realign(changed: &ChangedFile, index: &RustIndex) -> Option<ChangedFile> {
    let facts = find_file_facts(index, &changed.path)?;
    realign_in(
        changed,
        &facts.functions.iter().collect::<Vec<_>>(),
        &facts.source,
        facts.used_lexical_fallback,
    )
}

/// `functions` and `source` are the new file's.
fn realign_in(
    changed: &ChangedFile,
    functions: &[&FunctionFact],
    source: &str,
    used_lexical_fallback: bool,
) -> Option<ChangedFile> {
    let added = changed
        .added_lines
        .iter()
        .map(|line| (line.new_side_line, line))
        .collect::<BTreeMap<_, _>>();
    let mut ends = functions
        .iter()
        .copied()
        .filter(|function| {
            function.end_line > function.start_line && added.contains_key(&function.end_line)
        })
        .collect::<Vec<_>>();
    if ends.is_empty() || used_lexical_fallback {
        return None;
    }
    ends.sort_by_key(|function| function.end_line);

    let diff = without_carriage_returns(changed);
    let old_lines = reconstruct_old_lines_with_origins(source, &diff)?;
    let new_lines = source.lines().collect::<Vec<_>>();
    let mut unchanged = old_lines
        .iter()
        .enumerate()
        .filter_map(|(at, (new, _))| {
            Some(Unchanged {
                old: at + 1,
                new: (*new)?,
            })
        })
        .collect::<Vec<_>>();

    // Read only when a function's end has a candidate match below it.
    let mut old_functions: Option<Vec<FunctionFact>> = None;
    let mut moved = BTreeMap::new();
    for function in ends {
        if crate::analysis::cancellation::checkpoint().is_err() {
            return None;
        }
        let at = unchanged.partition_point(|line| line.new < function.end_line);
        let Some(first) = unchanged.get(at).copied() else {
            continue;
        };
        let above = at.checked_sub(1).and_then(|above| unchanged.get(above));
        let (old_above, new_above) = above.map_or((0, 0), |line| (line.old, line.new));
        let text = |line: usize| line.checked_sub(1).and_then(|at| new_lines.get(at));
        if !(new_above + 1..=function.end_line).any(|line| text(line) == text(first.new)) {
            continue;
        }
        if old_functions.is_none() {
            let old_source = old_lines
                .iter()
                .map(|(_, text)| text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let old = RaRustSyntaxAdapter
                .summarize_file(&changed.path, &old_source)
                .ok()?;
            if old.used_lexical_fallback {
                return None;
            }
            old_functions = Some(old.functions);
        }
        // The old function whose end starts at the first unchanged line below.
        let Some(old_function) = old_functions
            .iter()
            .flatten()
            .filter(|old| old.start_line < first.old && first.old <= old.end_line)
            .max_by_key(|old| old.start_line)
        else {
            continue;
        };
        // The old text can also have gone to a function that is new here, while
        // its own function is written anew below: a helper pulled out above
        // `scaled` (#17366), a second `store` for another target, or a `store`
        // of another type or module. A test `tests::scaled` is no `V::scaled`.
        let same_container = |other: &FunctionFact| {
            owner(other) == owner(old_function)
                && other.item.container == old_function.item.container
        };
        let namesake =
            |other: &&FunctionFact| other.name == old_function.name && same_container(other);
        let same_function = same_container(function)
            && if function.name == old_function.name {
                functions.iter().copied().filter(namesake).count()
                    <= old_functions.iter().flatten().filter(namesake).count()
            } else {
                functions
                    .iter()
                    .all(|other| other.name != old_function.name)
                    && old_above >= old_function.start_line
                    && new_above >= function.start_line
            };
        let count = old_function.end_line - first.old + 1;
        let Some(new_start) = (function.end_line + 1).checked_sub(count) else {
            continue;
        };
        // Every added line of the end must be this function's, below its
        // opening line and below the last line both files share.
        if !same_function || new_start <= function.start_line || new_start <= new_above {
            continue;
        }
        let Some(end) = unchanged.get(at..at + count) else {
            continue;
        };
        let whole_end = end.iter().enumerate().all(|(offset, line)| {
            line.old == first.old + offset && text(line.new) == text(new_start + offset)
        });
        // A removed line keeps its place in the new file only above the end.
        let removed_above = changed.removed_lines.iter().all(|removed| {
            removed.line <= old_above
                || removed.line >= first.old
                || removed.new_side_line <= new_start
        });
        if !whole_end || !removed_above {
            continue;
        }
        for (offset, line) in unchanged[at..at + count].iter_mut().enumerate() {
            let source = moved
                .remove(&(new_start + offset))
                .unwrap_or(new_start + offset);
            moved.insert(line.new, source);
            line.new = new_start + offset;
        }
    }
    if moved.is_empty() {
        return None;
    }

    let unchanged = unchanged
        .iter()
        .map(|line| line.new)
        .collect::<BTreeSet<_>>();
    let mut realigned = changed.clone();
    realigned
        .added_lines
        .retain(|line| !unchanged.contains(&line.new_side_line));
    for (new, source) in moved {
        // The two lines hold the same text, so the added line is reused whole.
        let mut line = (*added.get(&source)?).clone();
        line.line = new;
        line.new_side_line = new;
        realigned.added_lines.push(line);
    }
    realigned.added_lines.sort_by_key(|line| line.new_side_line);
    (realigned.added_lines.len() == changed.added_lines.len()).then_some(realigned)
}

/// The file, modules and `impl` a function stands in: its id without the name
/// and the ordinal that tells same-named functions apart.
fn owner(function: &FunctionFact) -> &str {
    let id = function.id.0.as_str();
    let id = match id.rsplit_once('#') {
        Some((id, ordinal)) if ordinal.bytes().all(|byte| byte.is_ascii_digit()) => id,
        _ => id,
    };
    id.strip_suffix(function.name.as_str()).unwrap_or(id)
}

/// The diff of a CRLF file spells the carriage return that `str::lines`
/// strips from the source.
fn without_carriage_returns(changed: &ChangedFile) -> Cow<'_, ChangedFile> {
    let mut lines = changed.added_lines.iter().chain(&changed.removed_lines);
    if !lines.any(|line| line.text.ends_with('\r')) {
        return Cow::Borrowed(changed);
    }
    let mut stripped = changed.clone();
    for line in stripped
        .added_lines
        .iter_mut()
        .chain(&mut stripped.removed_lines)
    {
        if line.text.ends_with('\r') {
            line.text.pop();
        }
    }
    Cow::Owned(stripped)
}
