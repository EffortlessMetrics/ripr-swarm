//! Which test code names the owner without ripr reading what it checks.
//!
//! A reading that withdraws credit judges the assertions ripr extracted. An
//! owner call it did not extract (`const verify = expect;
//! verify(owner("x"))`, a registration under another name, a runner script)
//! may be the check that notices the edit, so its presence keeps the credit.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use super::{
    Path, PathBuf, TypeScriptOwner, is_ident_byte, normalized_path, ts_mask_keeping_byte_offsets,
    ts_mask_literals_and_comments,
};

/// Calls that take the owner as a title and run nothing with it.
const TITLE_CALLS: [&str; 3] = ["describe", "suite", "context"];

/// `true` when `source` names the owner in code outside its imports, the
/// observed texts, and values the test holds or returns (`const r = f(1)`,
/// `() => f(1)`), which count only through a check that reads them.
/// `lines` are the 1-based lines of the assertions whose observed text was
/// substituted from a table row or a helper.
pub(super) fn owner_call_left_unread(
    source: &str,
    names: &[&str],
    observed: &[&str],
    lines: &[usize],
) -> bool {
    let code = code_with_ascii_spaces(source);
    if code.len() != source.len() {
        return true;
    }
    let imports = import_spans(&code);
    let held = text_spans(source, observed);
    let read_lines = line_spans(source, lines);
    // One file repeats the owner's name once for each of its assertions.
    distinct(names).into_iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            !imports
                .iter()
                .any(|(start, end)| (*start..*end).contains(&at))
                && !within_a_span(&held, at)
                && !within_a_span(&read_lines, at)
                && !only_holds_the_value(&code, at, at + name.len())
        })
    })
}

/// `source` with literals and comments masked and every byte in its place.
/// `identifier_offsets` takes a non-ASCII byte for a letter, so a no-break or
/// ideographic space beside a name becomes ASCII spaces of the same width.
fn code_with_ascii_spaces(source: &str) -> String {
    let code = ts_mask_keeping_byte_offsets(source);
    if code.is_ascii() {
        return code;
    }
    let mut spaced = String::with_capacity(code.len());
    for c in code.chars() {
        if !c.is_ascii() && (c.is_whitespace() || c == '\u{feff}') {
            spaced.extend(std::iter::repeat_n(' ', c.len_utf8()));
        } else {
            spaced.push(c);
        }
    }
    spaced
}

/// `true` when one of the `expected` sides reads a value that the file binds
/// from an owner call (`const want = f(7); expect(f(5)).toBe(want)`): it
/// moves with the edit.
pub(super) fn expected_moves_with_owner(source: &str, names: &[&str], expected: &[&str]) -> bool {
    let code = code_with_ascii_spaces(source);
    let mut bound: BTreeSet<&str> = BTreeSet::new();
    for name in distinct(names) {
        for at in identifier_offsets(&code, name) {
            let before = code.get(..at).unwrap_or_default();
            let statement = before
                .rfind([';', '\n'])
                .map_or(before, |end| before.get(end + 1..).unwrap_or_default());
            if let Some((binding, _)) = statement.split_once('=') {
                bound.extend(
                    binding
                        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                        .filter(|word| !matches!(*word, "" | "const" | "let" | "var" | "export")),
                );
            }
        }
    }
    !bound.is_empty()
        && distinct(expected).into_iter().any(|text| {
            let text = ts_mask_literals_and_comments(text);
            bound
                .iter()
                .any(|word| !identifier_offsets(&text, word).is_empty())
        })
}

/// `true` when a test file outside `judged` may run the owner in a way ripr
/// does not relate: it loads the owner's module, or a file that hands the
/// owner on, and names the owner or another name of it; or it loads a
/// file that discovery leaves out, such as a build of the module.
pub(super) fn another_test_may_run_owner(
    owner: &TypeScriptOwner,
    judged: &[&Path],
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let handed = HandedOn::read(owner, sources);
    let judged: Vec<String> = judged.iter().map(|path| normalized_path(path)).collect();
    sources.iter().any(|(path, text)| {
        super::super::discovery::is_test_file(path)
            && *path != owner.file
            && (super::super::returned_literal_pin_guard::loads_an_undiscovered_path(text)
                || !judged.contains(&normalized_path(path))
                    && handed.is_loaded_by(text)
                    && handed.is_named_in(text))
    })
}

/// The byte offsets of `name` in `code` as a whole identifier.
pub(super) fn identifier_offsets(code: &str, name: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    code.match_indices(name)
        .map(|(start, _)| start)
        .filter(|&start| {
            let end = start + name.len();
            (start == 0 || !is_ident_byte(bytes[start - 1]))
                && bytes.get(end).is_none_or(|&byte| !is_ident_byte(byte))
        })
        .collect()
}

/// The byte ranges of the import statements of masked `code`.
fn import_spans(code: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open: Option<usize> = None;
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let start = *open.get_or_insert(at);
        at += line.len();
        let statement = code.get(start..at).unwrap_or_default().trim();
        let is_import = statement
            .strip_prefix("import")
            .is_some_and(|rest| rest.starts_with([' ', '{', '*', '\n']));
        if !is_import {
            open = None;
        } else if !statement.contains('{') || statement.contains('}') {
            spans.push((start, at));
            open = None;
        }
    }
    spans
}

fn distinct<'a>(texts: &[&'a str]) -> BTreeSet<&'a str> {
    texts.iter().copied().collect()
}

/// The byte ranges of `source` that hold one of `texts`, in order and with
/// overlaps joined, so each text is looked for once however many mentions
/// are asked about.
fn text_spans(source: &str, texts: &[&str]) -> Vec<Range<usize>> {
    let mut found: Vec<(usize, usize)> = distinct(texts)
        .into_iter()
        .filter(|text| !text.is_empty())
        .flat_map(|text| {
            source
                .match_indices(text)
                .map(move |(start, _)| (start, start + text.len()))
        })
        .collect();
    found.sort_unstable();
    let mut spans: Vec<Range<usize>> = Vec::new();
    for (start, end) in found {
        match spans.last_mut() {
            Some(last) if start <= last.end => last.end = last.end.max(end),
            _ => spans.push(start..end),
        }
    }
    spans
}

fn within_a_span(spans: &[Range<usize>], at: usize) -> bool {
    let after = spans.partition_point(|span| span.start <= at);
    after
        .checked_sub(1)
        .and_then(|last| spans.get(last))
        .is_some_and(|span| span.contains(&at))
}

/// The byte ranges of the 1-based `lines` of `source`, in order.
fn line_spans(source: &str, lines: &[usize]) -> Vec<Range<usize>> {
    let lines: BTreeSet<usize> = lines.iter().copied().collect();
    let mut spans = Vec::new();
    let mut start = 0;
    for (index, line) in source.split_inclusive('\n').enumerate() {
        let end = start + line.len();
        if lines.contains(&(index + 1)) {
            spans.push(start..end);
        }
        start = end;
    }
    spans
}

/// `true` when the mention at `start..end` only names the owner for a later
/// read: an initializer, a returned value, a member of a binding pattern, an
/// object key, a title, or a member of another object.
fn only_holds_the_value(code: &str, start: usize, end: usize) -> bool {
    let (Some(before), Some(after)) = (code.get(..start), code.get(end..)) else {
        return false;
    };
    let mut before = before.trim_end();
    let after = after.trim_start();
    if let Some(receiver) = before.strip_suffix('.') {
        // `parser.parse(..)`: the receiver decides, and a namespace of the
        // owner's module is passed as part of the name.
        let receiver = receiver.trim_end_matches('?');
        before = receiver
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            .trim_end();
    }
    if after.starts_with(':') && before.ends_with(['{', ',']) {
        return true;
    }
    // `const { f } = lib` binds a name; `const api = { f }` hands the owner on.
    if after.starts_with([',', '}']) && before.ends_with(['{', ',']) {
        return in_declared_pattern(before);
    }
    if TITLE_CALLS.iter().any(|call| {
        before
            .strip_suffix('(')
            .is_some_and(|title| title.ends_with(call))
    }) {
        return true;
    }
    if let Some(rest) = before.strip_suffix("typeof") {
        before = rest.trim_end();
    } else if !is_called(after) {
        // `const g = f`: a later `g(5)` runs the owner under another name.
        return false;
    }
    before = before.strip_suffix("await").unwrap_or(before).trim_end();
    before.ends_with(['=', '?', ':']) || before.ends_with("=>") || before.ends_with("return")
}

/// Whether the text after a name calls it: `(..)` or `<T>(..)`.
fn is_called(after: &str) -> bool {
    after.starts_with('(')
        || after.strip_prefix('<').is_some_and(|types| {
            types
                .split_once('>')
                .is_some_and(|(_, rest)| rest.trim_start().starts_with('('))
        })
}

/// Whether `before` ends inside the braces of `const { ..`.
fn in_declared_pattern(before: &str) -> bool {
    let mut depth = 0usize;
    for (at, found) in before.rmatch_indices(['{', '}']) {
        if found == "}" {
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
        } else {
            let head = before.get(..at).unwrap_or_default().trim_end();
            return ["const", "let", "var"]
                .iter()
                .any(|keyword| head.ends_with(keyword));
        }
    }
    false
}

/// The other names under which the owner leaves its module, or a file that
/// hands it on: `export const h = f`, `export { f as h }`.
struct HandedOn {
    /// How a test names a file that hands the owner on, without its ending.
    stems: Vec<String>,
    names: Vec<String>,
    /// `export default f`: a test may import it under any name.
    under_any_name: bool,
}

impl HandedOn {
    fn read(owner: &TypeScriptOwner, sources: &HashMap<PathBuf, String>) -> Self {
        let mut handed = Self {
            stems: module_stems(&owner.file),
            names: vec![owner.name.clone()],
            under_any_name: false,
        };
        if let Some(text) = sources.get(&owner.file) {
            handed.take_names(text);
        }
        // A barrel can hand on what another barrel hands on.
        let mut read: Vec<&PathBuf> = vec![&owner.file];
        for _ in 0..4 {
            let before = read.len();
            for (path, text) in sources {
                if read.contains(&path)
                    || super::super::discovery::is_test_file(path)
                    || !text.contains("export")
                    || !handed.is_loaded_by(text)
                    || !(text.contains("export *") || handed.is_named_in(text))
                {
                    continue;
                }
                handed.take_names(text);
                handed.stems.extend(module_stems(path));
                read.push(path);
            }
            if read.len() == before {
                break;
            }
        }
        handed
    }

    /// Adds the names `text` binds to a name already known.
    fn take_names(&mut self, text: &str) {
        let code = ts_mask_literals_and_comments(text);
        let mut found = Vec::new();
        for name in &self.names {
            for at in identifier_offsets(&code, name) {
                let (Some(before), Some(after)) = (code.get(..at), code.get(at + name.len()..))
                else {
                    continue;
                };
                let (before, after) = (before.trim_end(), after.trim_start());
                if let Some(alias) = after.strip_prefix("as ") {
                    found.extend(first_word(alias));
                } else if before.ends_with("export default") {
                    self.under_any_name = true;
                } else if !is_called(after)
                    && !["function", "const", "let", "var"]
                        .iter()
                        .any(|keyword| before.ends_with(keyword))
                {
                    // `const h = f`, `const api = { f }`, `exports.h = f`.
                    for keyword in ["const ", "let ", "var ", "exports."] {
                        if let Some((_, bound)) = before.rsplit_once(keyword) {
                            found.extend(first_word(bound));
                        }
                    }
                }
            }
        }
        for name in found {
            if name == "default" {
                self.under_any_name = true;
            } else if !self.names.contains(&name) {
                self.names.push(name);
            }
        }
    }

    fn is_loaded_by(&self, text: &str) -> bool {
        self.stems.iter().any(|stem| {
            text.match_indices(stem.as_str()).any(|(at, _)| {
                let ends = text
                    .get(at + stem.len()..)
                    .is_some_and(|rest| rest.starts_with(['\'', '"', '`', '.']));
                let starts = text
                    .get(..at)
                    .is_some_and(|before| before.ends_with(['/', '\'', '"', '`']));
                starts && ends
            })
        })
    }

    fn is_named_in(&self, text: &str) -> bool {
        self.under_any_name
            || self
                .names
                .iter()
                .any(|name| !identifier_offsets(text, name).is_empty())
    }
}

/// How an import path can end when it loads `file`: `m`, and for an index
/// file also its directory, `.` and `..`.
fn module_stems(file: &Path) -> Vec<String> {
    let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
        return Vec::new();
    };
    let mut stems = vec![stem.to_string()];
    if stem == "index" {
        stems.extend([".".to_string(), "..".to_string()]);
        let directory = file.parent().and_then(Path::file_name);
        stems.extend(directory.and_then(|name| name.to_str()).map(String::from));
    }
    stems
}

fn first_word(text: &str) -> Option<String> {
    let word: String = text
        .trim_start()
        .chars()
        .take_while(|&c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        .collect();
    (!word.is_empty()).then_some(word)
}

/// The names other than its own under which the owner's module hands it on.
pub(super) fn other_names_of_owner(owner: &TypeScriptOwner, source: &str) -> Vec<String> {
    let mut handed = HandedOn {
        stems: Vec::new(),
        names: vec![owner.name.clone()],
        under_any_name: false,
    };
    handed.take_names(source);
    handed.names.split_off(1)
}

#[cfg(test)]
mod tests;
