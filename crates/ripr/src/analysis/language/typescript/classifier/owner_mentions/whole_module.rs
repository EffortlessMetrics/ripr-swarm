//! Whether a test that loads a whole module (`import * as lib from ".."`)
//! runs its functions without a name: `(lib as any)[key](5)` in a loop over
//! `Object.keys(lib)`, a spread copy, or a helper that takes the module.

mod every_member;
pub(super) use every_member::{MemberCall, calls_of_helper, calls_of_members};

use super::callers::last_word;
use super::{first_word, identifier_offsets, import_spans};

/// How many names one file may give a module before the search stops.
const MOST_NAMES: usize = 16;

/// What one place in the code does with the module.
enum Use {
    /// `lib.inc(5)`, `lib["inc"](5)`, `typeof lib[key]`.
    Named,
    /// `Object.values(lib)`, `lib["cla" + "mp"]`: any function may run.
    Any,
    /// `Object.keys(lib)`, `key in lib`: the keys, and no function yet.
    Lists,
    /// `lib[key]`, `Reflect.get(lib, key)`: a function under a worked out key.
    WorkedOut,
    /// `const copy = { ...lib }`, `const copy = lib as any`.
    Copied(String),
}

/// Whether the text of a file may do so; [`calls_of_members`] reads what it
/// does. `whole` are the names that the file gives the module.
pub(super) fn runs_members_unnamed(code: &str, whole: &[String]) -> bool {
    let imports = import_spans(code);
    let mut names: Vec<String> = Vec::new();
    for name in whole {
        if name != "default" && !names.contains(name) {
            names.push(name.clone());
        }
    }
    let (mut lists, mut worked_out) = (false, false);
    let mut next = 0;
    while let Some(name) = names.get(next).cloned() {
        next += 1;
        for at in identifier_offsets(code, &name) {
            let is_import = imports
                .iter()
                .any(|(start, end)| (*start..*end).contains(&at));
            if is_import {
                continue;
            }
            match use_at(code, at, name.len()) {
                Use::Named => {}
                Use::Any => return true,
                Use::Lists => lists = true,
                Use::WorkedOut => worked_out = true,
                Use::Copied(copy) => {
                    if !names.contains(&copy) && names.len() < MOST_NAMES {
                        names.push(copy);
                    }
                }
            }
        }
    }
    lists && worked_out
}

/// The names under which `import * as lib from ".."` binds a module.
pub(super) fn namespace_names(code: &str) -> Vec<String> {
    code.match_indices("* as ")
        .filter_map(|(at, text)| {
            let name = first_word(code.get(at + text.len()..)?)?;
            let after = code.get(at + text.len()..)?.trim_start();
            let after = after.get(name.len()..)?.trim_start();
            after.starts_with("from").then_some(name)
        })
        .collect()
}

fn use_at(code: &str, at: usize, len: usize) -> Use {
    let (Some(before), Some(after)) = (code.get(..at), code.get(at + len..)) else {
        return Use::Named;
    };
    // `const all = lib` without a semicolon ends with its line.
    let ends_its_line = after
        .trim_start_matches([' ', '\t', '\r'])
        .starts_with('\n');
    let (before, after) = without_cast(before.trim_end(), after.trim_start());
    if after.starts_with(['.', '(']) || after.starts_with("?.") && !after.starts_with("?.[") {
        return Use::Named;
    }
    let is_type = matches!(last_word(before), "typeof" | "keyof");
    if let Some(key) = after.strip_prefix("?.").unwrap_or(after).strip_prefix('[') {
        let key = key.split(']').next().unwrap_or_default();
        let key = key.trim();
        return if is_type {
            Use::Named
        } else if key.contains('+') || key.contains("${") {
            Use::Any
        } else if key.is_empty() || key.starts_with(['"', '\'', '`']) {
            Use::Named
        } else {
            Use::WorkedOut
        };
    }
    if is_type {
        return Use::Named;
    }
    if last_word(before) == "in" {
        return Use::Lists;
    }
    if let Some(head) = before.strip_suffix("...") {
        let head = head.trim_end();
        let copy = head
            .strip_suffix('{')
            .filter(|_| after.starts_with(['}', ',']))
            .and_then(|head| bound_name(head.trim_end()));
        return copy.map_or(Use::Any, Use::Copied);
    }
    if ends_its_line || after.starts_with([';', '\n', '}']) || after.is_empty() {
        return bound_name(before).map_or(Use::Named, Use::Copied);
    }
    let Some(callee) = before.strip_suffix('(') else {
        return Use::Named;
    };
    let method = last_word(callee);
    let receiver = callee
        .strip_suffix(method)
        .and_then(|head| head.strip_suffix('.'))
        .map(last_word);
    match (receiver, method) {
        (Some("Object"), "values" | "entries") => Use::Any,
        (Some("Object"), "keys" | "getOwnPropertyNames") | (Some("Reflect"), "ownKeys") => {
            Use::Lists
        }
        (Some("Reflect"), "get") => Use::WorkedOut,
        // `runAll(lib)`: what the helper does with it is not read.
        (None, method)
            if !callee.ends_with('.')
                && !matches!(
                    method,
                    "" | "expect" | "if" | "while" | "switch" | "return" | "String" | "Boolean"
                ) =>
        {
            Use::Any
        }
        _ => Use::Named,
    }
}

/// What stands around `lib` once `(lib as any)`, `lib as any` and `<any>lib`
/// read as `lib`.
fn without_cast<'a>(before: &'a str, after: &'a str) -> (&'a str, &'a str) {
    let mut before = before;
    if before.ends_with('>')
        && !before.ends_with("=>")
        && let Some(open) = before.rfind('<')
        && before
            .get(..open)
            .is_some_and(|head| head.trim_end().ends_with(['(', '=', ',']))
    {
        before = before.get(..open).unwrap_or_default().trim_end();
    }
    let mut after = after;
    while let Some(cast) = ["as ", "satisfies "]
        .iter()
        .find_map(|word| after.strip_prefix(word))
    {
        after = past_a_type(cast);
    }
    // `(lib)[key]`: the brackets hold nothing else. `run(lib)[key]` is a call.
    if let (Some(head), Some(rest)) = (before.strip_suffix('('), after.strip_prefix(')')) {
        let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | ')' | ']');
        let is_call = head.ends_with(is_word) || head.ends_with('>') && !head.ends_with("=>");
        if !is_call {
            return without_cast(head.trim_end(), rest.trim_start());
        }
    }
    (before, after)
}

/// What follows the type that `text` starts with.
fn past_a_type(text: &str) -> &str {
    let mut depth = 0usize;
    let mut last = ' ';
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            '>' if last == '=' => {}
            ')' | ']' | '}' | '>' if depth > 0 => depth -= 1,
            ')' | ']' | '}' | ',' | ';' | '\n' if depth == 0 => {
                return text.get(at..).unwrap_or_default();
            }
            _ if depth == 0 && last == ' ' => {
                let rest = text.get(at..).unwrap_or_default();
                if rest.starts_with("as ") || rest.starts_with("satisfies ") {
                    return rest;
                }
            }
            _ => {}
        }
        last = c;
    }
    ""
}

/// `copy` when `before` ends in `const copy: any =`.
fn bound_name(before: &str) -> Option<String> {
    let head = before.strip_suffix('=')?;
    let statement = head.rsplit([';', '\n', '{', '}']).next()?.trim_start();
    let statement = statement.strip_prefix("export ").unwrap_or(statement);
    let target = ["const ", "let ", "var "]
        .iter()
        .find_map(|keyword| statement.strip_prefix(keyword))?;
    first_word(target)
}

#[cfg(test)]
mod tests;
