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
        for keyword in [
            "def ",
            "async def ",
            "class ",
            "for ",
            "global ",
            "nonlocal ",
        ] {
            if let Some(rest) = line.strip_prefix(keyword) {
                if let Some(name) = leading_identifier(rest) {
                    self.other.insert(name.to_string());
                }
            }
        }
        if let Some(name) = leading_identifier(line) {
            let after = line[name.len()..].trim_start();
            let annotated = after.starts_with(':') && !after.starts_with(":=");
            let assigned = after.starts_with('=') && !after.starts_with("==");
            if annotated || assigned || after.starts_with(',') {
                self.other.insert(name.to_string());
            }
        }
        // `with ... as NAME`, `except ... as NAME`, and `NAME := ...`.
        for (index, _) in line.match_indices(" as ") {
            if let Some(name) = leading_identifier(&line[index + 4..]) {
                self.other.insert(name.to_string());
            }
        }
        for (index, _) in line.match_indices(":=") {
            let before = line[..index].trim_end();
            let start = before
                .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                .map_or(0, |at| at + 1);
            if start < before.len() {
                self.other.insert(before[start..].to_string());
            }
        }
    }
}

/// `a, b as c, (d)` -> `[(a, a), (b, c), (d, d)]`.
fn import_items(items: &str) -> Vec<(&str, &str)> {
    items
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split(',')
        .filter_map(|item| {
            let item = item.split('#').next().unwrap_or_default().trim();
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
        let line = raw.trim_end();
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
