//! Which test code names the owner without ripr reading what it checks.
//!
//! A reading that withdraws credit judges the assertions ripr extracted. An
//! owner call it did not extract (`const verify = expect;
//! verify(owner("x"))`, a registration under another name, a runner script)
//! may be the check that notices the edit, so its presence keeps the credit.

use std::collections::HashMap;

use super::{
    Path, PathBuf, TypeScriptOwner, normalized_path, projected_read::identifier_offsets,
    ts_mask_literals_and_comments,
};
use crate::analysis::language::typescript::discovery::resolve_relative_specifier;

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
    let code = ts_mask_literals_and_comments(source);
    if code.len() != source.len() {
        return true;
    }
    let imports = import_spans(&code);
    names.iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            !imports
                .iter()
                .any(|(start, end)| (*start..*end).contains(&at))
                && !within_a_text(source, observed, at)
                && !on_a_line(source, lines, at)
                && !only_holds_the_value(&code, at, at + name.len())
        })
    })
}

/// `true` when the expected side reads a value that the file binds from an
/// owner call (`const want = f(7); expect(f(5)).toBe(want)`): it moves with
/// the edit.
pub(super) fn expected_moves_with_owner(source: &str, names: &[&str], expected: &str) -> bool {
    let code = ts_mask_literals_and_comments(source);
    let expected = ts_mask_literals_and_comments(expected);
    names.iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            let before = code.get(..at).unwrap_or_default();
            let statement = before
                .rfind([';', '\n'])
                .map_or(before, |end| before.get(end + 1..).unwrap_or_default());
            statement.split_once('=').is_some_and(|(binding, _)| {
                binding
                    .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                    .filter(|word| !matches!(*word, "" | "const" | "let" | "var" | "export"))
                    .any(|word| !identifier_offsets(&expected, word).is_empty())
            })
        })
    })
}

/// `true` when a test file outside `judged` may run the owner in a way ripr
/// does not relate: it loads the owner's module, or a file that hands the
/// owner on, and names the owner or another name of it; or it checks
/// something in a file that discovery leaves out, such as a build of the
/// module. Type tests (`m.spec-d.ts`) run nothing.
pub(super) fn another_test_may_run_owner(
    owner: &TypeScriptOwner,
    judged: &[&Path],
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let handed = HandedOn::read(owner, sources);
    // A test runs a method only where it names the method.
    let method = (owner.class_name.is_some() && owner.name != "constructor").then_some(&owner.name);
    let is_named_in = |text: &str| match method {
        Some(name) => !identifier_offsets(text, name).is_empty(),
        None => handed.is_named_in(text),
    };
    let judged: Vec<String> = judged.iter().map(|path| normalized_path(path)).collect();
    sources.iter().any(|(path, text)| {
        super::super::discovery::is_test_file(path)
            && *path != owner.file
            && !is_type_test(path)
            && (super::super::returned_literal_pin_guard::loads_an_undiscovered_path(text)
                && (is_named_in(text) || checks_something(text))
                || !judged.contains(&normalized_path(path))
                    && handed.is_loaded_by(path, text)
                    && is_named_in(text))
    })
}

fn is_type_test(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.ends_with("-d"))
}

/// Whether `text` registers a test or asserts: a launcher or a generator
/// beside the tests (`tests/browser/launch.cjs`) does neither.
fn checks_something(text: &str) -> bool {
    let code = ts_mask_literals_and_comments(text);
    ["it", "test", "describe", "suite", "expect", "assert"]
        .iter()
        .any(|word| {
            identifier_offsets(&code, word).into_iter().any(|at| {
                // `/^a/.test(line)` is a regex.
                !code
                    .get(..at)
                    .is_some_and(|before| before.trim_end().ends_with('.'))
            })
        })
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

fn within_a_text(source: &str, texts: &[&str], at: usize) -> bool {
    texts.iter().any(|text| {
        !text.is_empty()
            && source
                .match_indices(text)
                .any(|(start, _)| (start..start + text.len()).contains(&at))
    })
}

fn on_a_line(source: &str, lines: &[usize], at: usize) -> bool {
    let line = source
        .get(..at)
        .map_or(0, |before| before.matches('\n').count() + 1);
    lines.contains(&line)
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
    if TITLE_CALLS
        .iter()
        .any(|call| before.ends_with(&format!("{call}(")))
    {
        return true;
    }
    if let Some(rest) = before.strip_suffix("typeof") {
        before = rest.trim_end();
    } else if !is_called(after) {
        // `const g = f`: a later `g(5)` runs the owner under another name.
        return false;
    }
    for word in ["new", "await"] {
        before = before.strip_suffix(word).unwrap_or(before).trim_end();
    }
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
    /// Those files, without their endings.
    modules: Vec<Vec<String>>,
    names: Vec<String>,
    /// `export default f`: a test may import it under any name.
    under_any_name: bool,
}

impl HandedOn {
    fn read(owner: &TypeScriptOwner, sources: &HashMap<PathBuf, String>) -> Self {
        let mut handed = Self {
            stems: module_stems(&owner.file),
            modules: vec![path_without_ending(&owner.file)],
            // A class carries its members along.
            names: vec![owner.class_name.as_ref().unwrap_or(&owner.name).clone()],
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
                    || !handed.is_loaded_by(path, text)
                    || !(text.contains("export *") || handed.is_named_in(text))
                {
                    continue;
                }
                handed.take_names(text);
                handed.stems.extend(module_stems(path));
                handed.modules.push(path_without_ending(path));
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

    /// Whether the file `path` with `text` imports one of the files. A path
    /// that is not relative may lead to any file with the same ending.
    fn is_loaded_by(&self, path: &Path, text: &str) -> bool {
        self.stems.iter().any(|stem| {
            text.match_indices(stem.as_str()).any(|(at, _)| {
                let ends = text
                    .get(at + stem.len()..)
                    .is_some_and(|rest| rest.starts_with(['\'', '"', '`', '.']));
                let starts = text
                    .get(..at)
                    .is_some_and(|before| before.ends_with(['/', '\'', '"', '`']));
                starts && ends && self.may_lead_here(path, text, at)
            })
        })
    }

    /// Whether the import path around `at` can be one of the files.
    fn may_lead_here(&self, importer: &Path, text: &str, at: usize) -> bool {
        const QUOTES: [char; 3] = ['\'', '"', '`'];
        let (Some(before), Some(after)) = (text.get(..at), text.get(at..)) else {
            return true;
        };
        let start = before.rfind(QUOTES).map_or(0, |quote| quote + 1);
        let end = after.find(QUOTES).map_or(text.len(), |quote| at + quote);
        let opener = text.get(..start.saturating_sub(1)).unwrap_or_default();
        if is_a_title(opener) {
            return false;
        }
        let Some(parts) = text
            .get(start..end)
            .and_then(|specifier| resolve_relative_specifier(importer, specifier))
        else {
            return true;
        };
        let named = path_without_ending(&parts.iter().collect::<PathBuf>());
        self.modules.iter().any(|module| {
            *module == named
                || *module == parts
                || module.split_last().is_some_and(|(file, directory)| {
                    file == "index" && (directory == named || directory == parts)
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

/// Whether a string right after `opener` is the title of a group or a test:
/// `describe('xorWith', ..)` loads nothing.
fn is_a_title(opener: &str) -> bool {
    opener.trim_end().strip_suffix('(').is_some_and(|head| {
        let word = head
            .rsplit(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '.')))
            .next()
            .unwrap_or_default();
        let call = word.split('.').next().unwrap_or_default();
        TITLE_CALLS.contains(&call) || matches!(call, "it" | "test")
    })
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

/// The parts of `file`, its last one without the ending.
fn path_without_ending(file: &Path) -> Vec<String> {
    normalized_path(&file.with_extension(""))
        .split('/')
        .map(str::to_string)
        .collect()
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
        modules: Vec::new(),
        names: vec![owner.name.clone()],
        under_any_name: false,
    };
    handed.take_names(source);
    handed.names.split_off(1)
}

#[cfg(test)]
mod tests;
