//! Which `with` item spellings call `contextlib.suppress` (#17971 review).
//!
//! A swallowing context manager drops the assertions in its body, so the
//! spelling alone must not decide it: `from contextlib import nullcontext as
//! suppress` lets a failure propagate, and `from contextlib import suppress
//! as quiet` swallows under another name. The scan reads the file's import
//! lines and the other statements that can bind a name, and resolves a
//! spelling only when exactly one binding makes it `contextlib.suppress`.
//! Anything else spelled `suppress` stays unresolved.

use std::collections::BTreeSet;

#[derive(Debug, Default)]
pub(super) struct SuppressBindings {
    /// Plain names bound by `from contextlib import suppress [as NAME]`.
    names: BTreeSet<String>,
    /// Names bound to the `contextlib` module by `import contextlib [as NAME]`.
    modules: BTreeSet<String>,
    /// Names bound by any other statement this scan recognises.
    other: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SuppressSpelling {
    /// The one binding of this spelling is `contextlib.suppress`.
    Suppress,
    /// The spelling names `suppress`, or a name bound to it, but its binding
    /// is missing, another object, or not the only one.
    Unresolved,
    /// Not a `suppress` spelling.
    NotSuppress,
}

impl SuppressBindings {
    pub(super) fn scan(text: &str) -> Self {
        let mut bindings = Self::default();
        for line in logical_lines(text) {
            bindings.read_line(line.trim());
        }
        bindings
    }

    pub(super) fn resolve(&self, spelling: &str) -> SuppressSpelling {
        if let Some((prefix, attr)) = spelling.rsplit_once('.') {
            if attr != "suppress" {
                return SuppressSpelling::NotSuppress;
            }
            return if self.modules.contains(prefix) && !self.other.contains(prefix) {
                SuppressSpelling::Suppress
            } else {
                SuppressSpelling::Unresolved
            };
        }
        if self.names.contains(spelling) {
            return if self.other.contains(spelling) {
                SuppressSpelling::Unresolved
            } else {
                SuppressSpelling::Suppress
            };
        }
        if spelling == "suppress" {
            SuppressSpelling::Unresolved
        } else {
            SuppressSpelling::NotSuppress
        }
    }

    fn read_line(&mut self, line: &str) {
        if let Some(rest) = line.strip_prefix("from ") {
            let Some((module, items)) = rest.split_once(" import ") else {
                return;
            };
            let from_contextlib = module.trim() == "contextlib";
            for (name, local) in import_items(items) {
                if name == "*" {
                    if from_contextlib {
                        self.names.insert("suppress".to_string());
                    } else {
                        self.other.insert("suppress".to_string());
                    }
                } else if from_contextlib && name == "suppress" {
                    self.names.insert(local.to_string());
                } else {
                    self.other.insert(local.to_string());
                }
            }
            return;
        }
        if let Some(rest) = line.strip_prefix("import ") {
            for (name, local) in import_items(rest) {
                if name == "contextlib" {
                    self.modules.insert(local.to_string());
                } else if local == name {
                    // `import a.b` binds `a`.
                    let root = name.split('.').next().unwrap_or(name);
                    self.other.insert(root.to_string());
                } else {
                    self.other.insert(local.to_string());
                }
            }
            return;
        }
        for keyword in ["def ", "async def ", "class ", "global ", "nonlocal "] {
            if let Some(name) = line.strip_prefix(keyword).and_then(leading_identifier) {
                self.other.insert(name.to_string());
            }
        }
        // `for a, suppress in ...` and `del a, suppress` bind or unbind every
        // listed name.
        for keyword in ["for ", "async for ", "del "] {
            if let Some(rest) = line.strip_prefix(keyword) {
                let targets = rest.split(" in ").next().unwrap_or_default();
                self.other.extend(identifiers(targets));
            }
        }
        if let Some((targets, value)) = assignment_split(line) {
            let names = identifiers(targets);
            // `quiet = suppress` or `ignore = contextlib.suppress` binds a
            // swallowing manager under a name no import shows: unresolved.
            if value.contains("suppress") {
                self.names.extend(names.iter().cloned());
            }
            self.other.extend(names);
        }
        // `with ... as NAME`, `except ... as NAME`, and `NAME := ...`.
        for (index, _) in line.match_indices(" as ") {
            if let Some(name) = line.get(index + 4..).and_then(leading_identifier) {
                self.other.insert(name.to_string());
            }
        }
        for (index, _) in line.match_indices(":=") {
            let before = line.get(..index).unwrap_or_default().trim_end();
            let start = before
                .char_indices()
                .rev()
                .find(|(_, ch)| !(ch.is_alphanumeric() || *ch == '_'))
                .map_or(0, |(at, ch)| at + ch.len_utf8());
            if let Some(name) = before.get(start..).filter(|name| !name.is_empty()) {
                self.other.insert(name.to_string());
            }
        }
    }
}

/// `targets = value` (also `targets: T = value`, `targets += value` and a bare
/// annotation `targets: T`) at statement start. `None` for a comparison, a
/// keyword argument inside a call, a quoted or commented line, or a
/// compound-statement header.
fn assignment_split(line: &str) -> Option<(&str, &str)> {
    let first = leading_identifier(line)?;
    if matches!(
        first,
        "if" | "elif"
            | "else"
            | "while"
            | "return"
            | "assert"
            | "with"
            | "lambda"
            | "yield"
            | "try"
            | "except"
            | "finally"
            | "match"
            | "case"
    ) {
        return None;
    }
    let mut depth = 0usize;
    for (index, ch) in line.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '\'' | '"' | '#' => return None,
            ':' if depth == 0 => {
                let rest = line.get(index + 1..).unwrap_or_default();
                if rest.starts_with('=') {
                    return None;
                }
                let value = rest.split_once('=').map_or("", |(_, value)| value);
                return Some((line.get(..index).unwrap_or_default(), value));
            }
            '=' if depth == 0 => {
                let next = line.get(index + 1..).unwrap_or_default();
                let previous = line.get(..index).unwrap_or_default();
                if next.starts_with('=') || previous.ends_with(['=', '!', '<', '>']) {
                    return None;
                }
                let targets = previous.trim_end_matches(|ch: char| "+-*/%&|^@".contains(ch));
                return Some((targets, next));
            }
            _ => {}
        }
    }
    None
}

/// Every plain name in a target list such as `a, (b, *suppress)`. Attribute
/// and subscript targets (`obj.x`, `d[k]`) bind no plain name.
fn identifiers(targets: &str) -> Vec<String> {
    targets
        .split([',', '(', ')', '[', ']'])
        .map(|part| part.trim().trim_start_matches('*'))
        .filter_map(|part| {
            let name = leading_identifier(part)?;
            (name.len() == part.len()).then(|| name.to_string())
        })
        .collect()
}

/// The line before an unquoted `#`. A `#` inside a quoted string on the line
/// is kept, so `x = "#"` reads whole.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (index, ch) in line.char_indices() {
        match (quote, ch) {
            (None, '#') => return line.get(..index).unwrap_or(line),
            (None, '\'' | '"') => quote = Some(ch),
            (Some(open), _) if ch == open => quote = None,
            _ => {}
        }
    }
    line
}

/// `a, b as c, (d)` -> `[(a, a), (b, c), (d, d)]`.
fn import_items(items: &str) -> Vec<(&str, &str)> {
    items
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split(',')
        .filter_map(|item| {
            let item = item.trim();
            if item.is_empty() {
                return None;
            }
            Some(match item.split_once(" as ") {
                Some((name, local)) => (name.trim(), local.trim()),
                None => (item, item),
            })
        })
        .collect()
}

fn leading_identifier(text: &str) -> Option<&str> {
    let end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(text.len());
    let name = &text[..end];
    (!name.is_empty() && !name.starts_with(|ch: char| ch.is_ascii_digit())).then_some(name)
}

/// Physical lines joined across `\` continuations and an open `(` in an
/// import, so `from contextlib import (\n    suppress,\n)` reads as one line.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut open_import = false;
    for raw in text.lines() {
        let line = strip_comment(raw).trim_end();
        if open_import {
            current.push(' ');
            current.push_str(line.trim());
            if line.contains(')') {
                open_import = false;
                lines.push(std::mem::take(&mut current));
            }
            continue;
        }
        if let Some(head) = line.strip_suffix('\\') {
            current.push_str(head);
            current.push(' ');
            continue;
        }
        current.push_str(line);
        let trimmed = current.trim_start();
        if (trimmed.starts_with("from ") || trimmed.starts_with("import "))
            && current.contains('(')
            && !current.contains(')')
        {
            open_import = true;
            continue;
        }
        lines.push(std::mem::take(&mut current));
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests;
