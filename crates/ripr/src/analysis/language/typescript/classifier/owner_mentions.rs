//! Which test code names the owner without ripr reading what it checks.
//!
//! A reading that withdraws credit judges the assertions ripr extracted. An
//! owner call it did not extract (`const verify = expect;
//! verify(owner("x"))`, a registration under another name, a runner script)
//! may be the check that notices the edit, so its presence keeps the credit.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ops::Range;

use super::{
    Path, PathBuf, TypeScriptOwner, is_ident_byte, normalized_path, ts_mask_literals_and_comments,
};

/// Calls that take the owner as a title and run nothing with it.
const TITLE_CALLS: [&str; 3] = ["describe", "suite", "context"];

/// Calls that run a function and drop what it returns.
const RUNNER_CALLS: [&str; 8] = [
    "it",
    "test",
    "beforeEach",
    "beforeAll",
    "before",
    "afterEach",
    "afterAll",
    "after",
];

/// The place of one observed expression that ripr judges.
pub(super) struct Read<'a> {
    pub(super) text: &'a str,
    /// Where it is written. `None` when a table row or a helper filled it in.
    pub(super) start: Option<usize>,
    /// 1-based line of its assertion.
    pub(super) line: usize,
}

/// `true` when `source` names the owner in code that may be a check ripr does
/// not judge. Not such a check: an import, a mention inside one of `reads`,
/// and a value the test holds (`const r = f(1)`, `const run = () => f(1)`)
/// when every use of the name that holds it is inside one of `reads`.
pub(super) fn owner_call_left_unread(source: &str, names: &[&str], reads: &[Read<'_>]) -> bool {
    let code = ts_mask_literals_and_comments(source);
    if code.len() != source.len() {
        return true;
    }
    let imports = import_spans(&code);
    let read = read_spans(source, reads);
    // One file repeats the owner's name once for each of its assertions.
    distinct(names).into_iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            !imports
                .iter()
                .any(|(start, end)| (*start..*end).contains(&at))
                && !within_a_span(&read, at)
                && match held(&code, at, at + name.len()) {
                    Held::Nowhere => true,
                    Held::Dropped => false,
                    Held::By { names, scope } => names
                        .iter()
                        .any(|name| used_outside(&code, name, &scope, &read)),
                }
        })
    })
}

/// `true` when one of the `expected` sides reads a value that the file binds
/// from an owner call (`const want = f(7); expect(f(5)).toBe(want)`): it
/// moves with the edit.
pub(super) fn expected_moves_with_owner(source: &str, names: &[&str], expected: &[&str]) -> bool {
    let code = ts_mask_literals_and_comments(source);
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

/// `true` when a test may run the owner in a way ripr does not judge. A test
/// file outside `judged` does when it loads the owner's module, or a file
/// that hands the owner on or calls it, and names what that file gives it; or
/// when it loads a file that discovery leaves out, such as a build of the
/// module. A judged file does when it uses such a name outside its `reads`.
pub(super) fn another_test_may_run_owner(
    owner: &TypeScriptOwner,
    judged: &[(&Path, Vec<Read<'_>>)],
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let Some(handed) = HandedOn::read(owner, sources) else {
        return true;
    };
    let judged: Vec<(String, &[Read<'_>])> = judged
        .iter()
        .map(|(path, reads)| (normalized_path(path), reads.as_slice()))
        .collect();
    sources.iter().any(|(path, text)| {
        if !super::super::discovery::is_test_file(path) || *path == owner.file {
            return false;
        }
        if super::super::returned_literal_pin_guard::loads_an_undiscovered_path(text) {
            return true;
        }
        let path = normalized_path(path);
        match judged.iter().find(|(judged, _)| *judged == path) {
            None => handed.is_named_in(text),
            Some((_, reads)) => {
                let names = handed.names_given_to(text);
                let names: Vec<&str> = names
                    .into_iter()
                    .filter(|name| *name != owner.name)
                    .collect();
                owner_call_left_unread(text, &names, reads)
            }
        }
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

/// The byte ranges of `reads`, in order and with overlaps joined. The same
/// text elsewhere in the file is another expression: a local of that name may
/// hold another value there.
fn read_spans(source: &str, reads: &[Read<'_>]) -> Vec<Range<usize>> {
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        lines.push(at..at + line.len());
        at += line.len();
    }
    let mut found: Vec<Range<usize>> = reads
        .iter()
        .filter_map(|read| {
            let line = lines.get(read.line.checked_sub(1)?).cloned();
            let Some(start) = read.start else {
                return line;
            };
            if source.get(start..)?.starts_with(read.text) {
                return Some(start..start + read.text.len());
            }
            // The text names what a local holds, not what is written here.
            let after = lines.partition_point(|line| line.start <= start);
            Some(start..lines.get(after.checked_sub(1)?)?.end)
        })
        .collect();
    found.sort_unstable_by_key(|span| (span.start, span.end));
    let mut spans: Vec<Range<usize>> = Vec::new();
    for span in found {
        match spans.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => spans.push(span),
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

/// What becomes of the value at a mention of the owner.
enum Held {
    /// It goes somewhere this reader does not follow.
    Nowhere,
    /// Nothing reads it: a title, a type, a key, a value a runner drops.
    Dropped,
    /// One of `names` holds it, inside `scope`.
    By {
        names: Vec<String>,
        scope: Range<usize>,
    },
}

fn held(code: &str, start: usize, end: usize) -> Held {
    let (Some(before), Some(after)) = (code.get(..start), code.get(end..)) else {
        return Held::Nowhere;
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
        return Held::Dropped;
    }
    // `const { f } = lib` binds a name; `const api = { f }` hands the owner on.
    if after.starts_with([',', '}']) && before.ends_with(['{', ',']) {
        return if in_declared_pattern(before) {
            Held::Dropped
        } else {
            Held::Nowhere
        };
    }
    if TITLE_CALLS.iter().any(|call| {
        before
            .strip_suffix('(')
            .is_some_and(|title| title.ends_with(call))
    }) || before.ends_with("typeof")
    {
        return Held::Dropped;
    }
    if !is_called(after) {
        // `const g = f`: a later `g(5)` runs the owner under another name.
        return Held::Nowhere;
    }
    if !ends_its_expression(after) {
        // `f(5).then(check)`, `f(5) || fail()`.
        return Held::Nowhere;
    }
    before = before.strip_suffix("await").unwrap_or(before).trim_end();
    if let Some(target) = before.strip_suffix('=') {
        return held_by_target(code, statement_of(target));
    }
    if before.ends_with("return") {
        return held_by_function(code, before);
    }
    if !(before.ends_with(['?', ':']) || before.ends_with("=>")) {
        return Held::Nowhere;
    }
    let statement = statement_of(before);
    let head = statement.1;
    if let Some(at) = plain_assignment(head) {
        return held_by_target(code, (statement.0, head.get(..at).unwrap_or_default()));
    }
    if head.trim_start().starts_with("return") {
        return held_by_function(code, before);
    }
    if before
        .strip_suffix("=>")
        .is_some_and(|_| is_runner_callback(head))
    {
        Held::Dropped
    } else {
        Held::Nowhere
    }
}

/// Whether nothing takes the value of the call that `after` starts with, other
/// than a plain member read (`f(5).value`).
fn ends_its_expression(after: &str) -> bool {
    let Some(rest) = after
        .find('(')
        .and_then(|open| after.get(open..))
        .and_then(after_brackets)
    else {
        return false;
    };
    let mut rest = rest;
    loop {
        rest = rest.strip_prefix('!').unwrap_or(rest);
        let Some(member) = rest.strip_prefix("?.").or_else(|| rest.strip_prefix('.')) else {
            break;
        };
        let Some(word) = first_word(member) else {
            return false;
        };
        rest = member.get(word.len()..).unwrap_or_default();
        if rest.starts_with(['(', '<', '`']) {
            return false;
        }
    }
    let line = rest.split('\n').next().unwrap_or_default().trim();
    let next = rest.trim_start();
    if line.is_empty() {
        // The expression may go on below.
        return next.is_empty()
            || next.starts_with(|c: char| {
                c.is_alphanumeric() || matches!(c, '_' | '$' | '}' | ')' | ';' | '@' | '{')
            });
    }
    next.starts_with([';', ')', '}']) || next.starts_with("as ")
}

/// The text after the bracket that closes the one `text` starts with.
fn after_brackets(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, found) in text.match_indices(['(', ')', '[', ']', '{', '}']) {
        if matches!(found, "(" | "[" | "{") {
            depth += 1;
        } else {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return text.get(at + 1..);
            }
        }
    }
    None
}

/// The start and text of the statement that `before` ends in.
fn statement_of(before: &str) -> (usize, &str) {
    let start = before.rfind([';', '\n']).map_or(0, |at| at + 1);
    (start, before.get(start..).unwrap_or_default())
}

/// The names that the left side of an assignment binds.
fn held_by_target(code: &str, (start, target): (usize, &str)) -> Held {
    // `it("b", () => { r = f(1)`: the target follows the block's brace.
    let inner = target
        .rfind("=>")
        .map(|at| at + 2)
        .or_else(|| target.rfind(") {").map(|at| at + 1))
        .unwrap_or(0);
    let text = target.get(inner..).unwrap_or_default();
    let skipped = text.len()
        - text
            .trim_start_matches(|c: char| c.is_whitespace() || c == '{')
            .len();
    let has_block = inner > 0;
    let (start, text) = if has_block {
        (
            start + inner + skipped,
            text.get(skipped..).unwrap_or_default(),
        )
    } else {
        (start, text)
    };
    let text = text.trim_start();
    let text = text.strip_prefix("export ").unwrap_or(text).trim_start();
    let is_var = text.starts_with("var ");
    let declared = ["const ", "let ", "var "]
        .iter()
        .find_map(|keyword| text.strip_prefix(keyword));
    let pattern = declared
        .unwrap_or(text)
        .trim_start_matches(|c: char| c.is_whitespace() || c == '(');
    let is_pattern = pattern.starts_with(['{', '[']);
    let end = if is_pattern {
        pattern.find(['}', ']']).unwrap_or(pattern.len())
    } else {
        0
    };
    // `const a = 1, r = f(5)` binds the last name, which this reader leaves.
    if pattern.get(end..).is_none_or(|rest| rest.contains(',')) {
        return Held::Nowhere;
    }
    let names: Vec<String> = if is_pattern {
        pattern
            .get(..end)
            .unwrap_or_default()
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .filter(|word| !word.is_empty())
            .map(String::from)
            .collect()
    } else {
        first_word(pattern).into_iter().collect()
    };
    if names.is_empty() {
        return Held::Nowhere;
    }
    let scope = if declared.is_some() && !is_var {
        enclosing_block(code, start)
    } else {
        0..code.len()
    };
    Held::By { names, scope }
}

/// The name of the function that returns the value at the end of `before`.
fn held_by_function(code: &str, before: &str) -> Held {
    let mut before = before;
    loop {
        let Some(open) = unmatched_open_brace(before) else {
            return Held::Nowhere;
        };
        let head = before.get(..open).unwrap_or_default().trim_end();
        let (start, text) = statement_of(head);
        let text = text.trim_start_matches(|c: char| c.is_whitespace() || c == '}');
        let is_block = [
            "if", "else", "for", "while", "do", "try", "catch", "finally", "switch",
        ]
        .iter()
        .any(|keyword| {
            text.strip_prefix(keyword)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '(', '{']))
        });
        if is_block {
            before = head;
            continue;
        }
        if is_runner_callback(text) {
            return Held::Dropped;
        }
        if let Some((_, named)) = text.rsplit_once("function ") {
            return match first_word(named) {
                Some(name) => Held::By {
                    names: vec![name],
                    scope: enclosing_block(code, start),
                },
                None => Held::Nowhere,
            };
        }
        if let Some(at) = plain_assignment(text) {
            let text = text.get(..at).unwrap_or_default();
            return held_by_target(code, (start, text));
        }
        return Held::Nowhere;
    }
}

/// The offset of the first `=` of `text` that assigns.
fn plain_assignment(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    text.match_indices('=').map(|(at, _)| at).find(|&at| {
        !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
            && !matches!(
                at.checked_sub(1).and_then(|at| bytes.get(at)),
                Some(b'=' | b'!' | b'<' | b'>')
            )
    })
}

/// Whether `head` ends in the parameters of a function handed straight to a
/// runner, which drops what it returns: `it("name", async () =>`,
/// `beforeEach(function ()`, `it.each(rows)("name", (a) =>`.
fn is_runner_callback(head: &str) -> bool {
    let head = head.trim();
    let is_runner = first_word(head).is_some_and(|word| {
        RUNNER_CALLS.contains(&word.as_str())
            && head
                .get(word.len()..)
                .is_some_and(|rest| rest.starts_with(['(', '.']))
    });
    let callback = head.strip_suffix("=>").unwrap_or(head).trim_end();
    let callback = match callback.strip_suffix(')') {
        Some(inner) => match inner.rfind('(') {
            // A parameter with brackets of its own is not read.
            Some(open) if !inner.get(open..).is_some_and(|text| text.contains(')')) => {
                inner.get(..open).unwrap_or_default().trim_end()
            }
            _ => return false,
        },
        None => callback
            .trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$'))
            .trim_end(),
    };
    let callback = callback
        .strip_suffix("function")
        .unwrap_or(callback)
        .trim_end();
    let callback = callback
        .strip_suffix("async")
        .unwrap_or(callback)
        .trim_end();
    let depth = callback
        .matches('(')
        .count()
        .checked_sub(callback.matches(')').count());
    is_runner && callback.ends_with(['(', ',']) && depth == Some(1)
}

fn unmatched_open_brace(before: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, found) in before.rmatch_indices(['{', '}']) {
        if found == "}" {
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
        } else {
            return Some(at);
        }
    }
    None
}

/// The innermost braces around `at`, or the whole file.
fn enclosing_block(code: &str, at: usize) -> Range<usize> {
    let Some(open) = unmatched_open_brace(code.get(..at).unwrap_or_default()) else {
        return 0..code.len();
    };
    let mut depth = 0usize;
    let after = code.get(open + 1..).unwrap_or_default();
    for (offset, found) in after.match_indices(['{', '}']) {
        if found == "{" {
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
        } else {
            return open..open + 1 + offset;
        }
    }
    open..code.len()
}

/// Whether `name` is used inside `scope` other than where it is bound, and
/// outside every judged expression.
fn used_outside(code: &str, name: &str, scope: &Range<usize>, read: &[Range<usize>]) -> bool {
    identifier_offsets(code.get(scope.clone()).unwrap_or_default(), name)
        .into_iter()
        .map(|at| scope.start + at)
        .any(|at| {
            let before = code.get(..at).unwrap_or_default().trim_end();
            let after = code.get(at + name.len()..).unwrap_or_default().trim_start();
            let is_bound = ["const", "let", "var", "function"]
                .iter()
                .any(|keyword| before.ends_with(keyword))
                || after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>")
                || after.starts_with([',', '}', ']']) && in_declared_pattern(before);
            // `state.r` is another name; `...r` reads this one.
            let is_member = before.ends_with('.') && !before.ends_with("...");
            !is_bound && !is_member && !within_a_span(read, at)
        })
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

/// What each file gives a test that runs the owner: the owner, another name of
/// it (`export const h = f`, `export { f as h }`), or a declaration that calls
/// it (`export const g = (n) => f(n) + 1`), callers of callers included.
struct HandedOn {
    files: Vec<HandedFile>,
}

#[derive(Clone, Default)]
struct HandedFile {
    /// How a test names the file, without its ending.
    stems: Vec<String>,
    names: BTreeSet<String>,
    /// `export default f`, or a use this reader cannot name.
    under_any_name: bool,
}

/// A source file that may hand the owner on, and what it loads.
struct Loader<'a> {
    path: &'a PathBuf,
    text: &'a str,
    loads: BTreeSet<&'a str>,
    /// Names it takes from a package, which may be one of this workspace.
    from_packages: BTreeSet<&'a str>,
}

/// How many times a file may be read again because one it loads gained a
/// name. Past it the search has no answer.
const MOST_READS: usize = 8192;

impl HandedOn {
    /// `None` when the callers are too many to follow.
    fn read(owner: &TypeScriptOwner, sources: &HashMap<PathBuf, String>) -> Option<Self> {
        let mut loaders: Vec<Loader<'_>> = sources
            .iter()
            .filter(|(path, text)| {
                **path != owner.file
                    && !super::super::discovery::is_test_file(path)
                    && text.contains("export")
            })
            .map(|(path, text)| Loader {
                path,
                text,
                loads: loaded_stems(text),
                from_packages: names_from_packages(text),
            })
            .collect();
        loaders.sort_unstable_by_key(|loader| loader.path);
        let mut by_stem: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut by_package_name: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, loader) in loaders.iter().enumerate() {
            for &stem in &loader.loads {
                by_stem.entry(stem).or_default().push(at);
            }
            for &name in &loader.from_packages {
                by_package_name.entry(name).or_default().push(at);
            }
        }
        let mut module = HandedFile {
            stems: module_stems(&owner.file),
            names: BTreeSet::from([owner.name.clone()]),
            under_any_name: false,
        };
        if let Some(text) = sources.get(&owner.file) {
            module.take_names(text);
        }
        let mut found: Vec<Option<HandedFile>> = vec![None; loaders.len()];
        let mut open = VecDeque::from([module.clone()]);
        let mut reads = 0usize;
        while let Some(given) = open.pop_front() {
            let by_stems = given
                .stems
                .iter()
                .filter_map(|stem| by_stem.get(stem.as_str()));
            let by_names = given
                .names
                .iter()
                .filter_map(|name| by_package_name.get(name.as_str()));
            let takers: BTreeSet<usize> = by_stems.chain(by_names).flatten().copied().collect();
            for at in takers {
                let loader = loaders.get(at)?;
                if given.stems == module_stems(loader.path) {
                    continue;
                }
                reads += 1;
                if reads > MOST_READS {
                    return None;
                }
                let before = found.get(at)?.clone().unwrap_or_default();
                let mut file = before.clone();
                file.under_any_name |= given.under_any_name;
                if loader.text.contains("export *") {
                    file.names.extend(given.names.iter().cloned());
                } else {
                    file.names.extend(
                        given
                            .names
                            .iter()
                            .filter(|name| !identifier_offsets(loader.text, name).is_empty())
                            .cloned(),
                    );
                }
                if file.names.len() > before.names.len() {
                    file.take_names(loader.text);
                }
                if file.names.len() > before.names.len()
                    || file.under_any_name != before.under_any_name
                {
                    file.stems = module_stems(loader.path);
                    open.push_back(file.clone());
                    *found.get_mut(at)? = Some(file);
                }
            }
        }
        let mut files = vec![module];
        files.extend(found.into_iter().flatten());
        Some(Self { files })
    }

    /// Every name under which `text` can use what the files it loads give it.
    fn names_given_to<'a>(&'a self, text: &'a str) -> BTreeSet<&'a str> {
        let loads = loaded_stems(text);
        let packages = names_from_packages(text);
        let mut names = BTreeSet::new();
        for file in &self.files {
            if file.is_among(&loads) {
                names.extend(file.names.iter().map(String::as_str));
                if file.under_any_name {
                    names.insert("default");
                    names.extend(whole_module_names(text, &file.stems));
                }
            } else {
                names.extend(
                    file.names
                        .iter()
                        .map(String::as_str)
                        .filter(|name| packages.contains(name)),
                );
            }
        }
        let renamed = renamed_in(text, &names);
        names.extend(renamed);
        names
    }

    fn is_named_in(&self, text: &str) -> bool {
        let loads = loaded_stems(text);
        let packages = names_from_packages(text);
        self.files.iter().any(|file| {
            let mut names = file.names.iter();
            if file.is_among(&loads) {
                file.under_any_name || names.any(|name| !identifier_offsets(text, name).is_empty())
            } else {
                names.any(|name| packages.contains(name.as_str()))
            }
        })
    }
}

impl HandedFile {
    fn is_among(&self, loads: &BTreeSet<&str>) -> bool {
        self.stems.iter().any(|stem| loads.contains(stem.as_str()))
    }

    /// Adds the names `text` binds to a name already known, and the
    /// declarations that use one.
    fn take_names(&mut self, text: &str) {
        let code = ts_mask_literals_and_comments(text);
        let mut open: Vec<String> = self.names.iter().cloned().collect();
        while let Some(name) = open.pop() {
            let mut found = Vec::new();
            for at in identifier_offsets(&code, &name) {
                let (Some(before), Some(after)) = (code.get(..at), code.get(at + name.len()..))
                else {
                    continue;
                };
                let (before, after) = (before.trim_end(), after.trim_start());
                if let Some(alias) = after.strip_prefix("as ") {
                    found.extend(first_word(alias));
                } else if before.ends_with("export default") {
                    self.under_any_name = true;
                } else if !["function", "const", "let", "var"]
                    .iter()
                    .any(|keyword| before.ends_with(keyword))
                {
                    match declaration_around(&code, at) {
                        Around::Nothing => {}
                        Around::Declared { name, by_default } => {
                            self.under_any_name |= by_default;
                            found.push(name);
                        }
                        Around::Unnamed => self.under_any_name = true,
                    }
                }
            }
            for name in found {
                if name == "default" {
                    self.under_any_name = true;
                } else if self.names.insert(name.clone()) {
                    open.push(name);
                }
            }
        }
    }
}

/// The names of an `import { .. } from 'package'`: a path that starts with
/// neither `.` nor `/`.
fn names_from_packages(text: &str) -> BTreeSet<&str> {
    let mut names = BTreeSet::new();
    for (start, end) in import_spans(text) {
        let Some((list, from)) = text
            .get(start..end)
            .and_then(|import| import.rsplit_once('}'))
        else {
            continue;
        };
        let is_package = from
            .split(['\'', '"'])
            .nth(1)
            .is_some_and(|path| !path.starts_with(['.', '/']));
        if is_package && let Some((_, list)) = list.split_once('{') {
            names.extend(
                list.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                    .filter(|word| !word.is_empty()),
            );
        }
    }
    names
}

/// The local names of a default or whole-module import of a file with one of
/// `stems`: `import h from`, `import * as h from`, `const h = require(..)`.
fn whole_module_names<'a>(text: &'a str, stems: &[String]) -> Vec<&'a str> {
    text.lines()
        .filter(|line| {
            let loads = loaded_stems(line);
            stems.iter().any(|stem| loads.contains(stem.as_str()))
        })
        .filter_map(|line| {
            let line = line.trim_start();
            let bound = ["import ", "const ", "let ", "var "]
                .iter()
                .find_map(|keyword| line.strip_prefix(keyword))?
                .trim_start();
            let bound = bound
                .strip_prefix('*')
                .and_then(|rest| rest.trim_start().strip_prefix("as "))
                .unwrap_or(bound)
                .trim_start();
            let end = bound
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .unwrap_or(bound.len());
            bound.get(..end).filter(|name| !name.is_empty())
        })
        .collect()
}

/// The local names that `text` gives one of `names`: `g as h`, `{ g: h }`.
fn renamed_in<'a>(text: &'a str, names: &BTreeSet<&str>) -> Vec<&'a str> {
    let mut renamed = Vec::new();
    for name in names {
        for at in identifier_offsets(text, name) {
            let after = text.get(at + name.len()..).unwrap_or_default().trim_start();
            let Some(local) = after
                .strip_prefix("as ")
                .or_else(|| after.strip_prefix(':'))
            else {
                continue;
            };
            let local = local.trim_start();
            let end = local
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .unwrap_or(local.len());
            renamed.extend(local.get(..end).filter(|name| !name.is_empty()));
        }
    }
    renamed
}

/// The module-level statement around a use of the owner.
enum Around {
    /// An import, an export list or a type.
    Nothing,
    Declared {
        name: String,
        by_default: bool,
    },
    /// A statement that declares no name this reader can give.
    Unnamed,
}

/// Reads the last line above `at` that starts at the margin with something
/// other than a closing bracket.
fn declaration_around(code: &str, at: usize) -> Around {
    let line_end = code
        .get(at..)
        .and_then(|rest| rest.find('\n'))
        .map_or(code.len(), |end| at + end);
    let Some(head) = code
        .get(..line_end)
        .unwrap_or_default()
        .rsplit('\n')
        .find(|line| !line.is_empty() && !line.starts_with([' ', '\t', '\r', '}', ')', ']', '{']))
    else {
        return Around::Unnamed;
    };
    let mut words = head;
    let mut by_default = false;
    loop {
        let Some(word) = first_word(words) else {
            return if by_default || !head.starts_with("export") {
                Around::Unnamed
            } else {
                // `export { f }`, `export * from`.
                Around::Nothing
            };
        };
        let rest = words.trim_start().get(word.len()..).unwrap_or_default();
        match word.as_str() {
            "export" | "async" | "declare" | "abstract" => words = rest,
            "default" => {
                by_default = true;
                words = rest;
            }
            "import" | "type" | "interface" => return Around::Nothing,
            "function" | "class" | "const" | "let" | "var" | "enum" | "namespace" => {
                let rest = rest.trim_start().trim_start_matches('*');
                return match first_word(rest) {
                    Some(name) => Around::Declared { name, by_default },
                    None => Around::Unnamed,
                };
            }
            "exports" => {
                return match rest.strip_prefix('.').and_then(first_word) {
                    Some(name) => Around::Declared { name, by_default },
                    None => Around::Unnamed,
                };
            }
            _ => return Around::Unnamed,
        }
    }
}

/// The last part of every path that `text` quotes, with and without what
/// follows each dot.
fn loaded_stems(text: &str) -> BTreeSet<&str> {
    const QUOTES: [char; 3] = ['\'', '"', '`'];
    let mut stems = BTreeSet::new();
    let mut start = None;
    for (at, found) in text.match_indices(['\'', '"', '`', '/', '\n']) {
        if let Some(part) = start.and_then(|start| text.get(start..at))
            && found.starts_with(QUOTES)
            && !part.is_empty()
        {
            stems.insert(part);
            stems.extend(
                part.match_indices('.')
                    .filter_map(|(dot, _)| part.get(..dot))
                    .filter(|stem| !stem.is_empty()),
            );
        }
        start = (found != "\n").then_some(at + 1);
    }
    stems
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

/// The names other than its own under which a test of the owner's module can
/// run it.
pub(super) fn other_names_of_owner(owner: &TypeScriptOwner, source: &str) -> Vec<String> {
    let mut handed = HandedFile {
        names: BTreeSet::from([owner.name.clone()]),
        ..HandedFile::default()
    };
    handed.take_names(source);
    handed.names.remove(&owner.name);
    handed.names.into_iter().collect()
}

#[cfg(test)]
mod tests;
