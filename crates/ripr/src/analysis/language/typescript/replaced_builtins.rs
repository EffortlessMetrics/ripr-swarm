//! Whether a file may put other code in place of a built-in.
//!
//! A reading that runs both versions of an owner knows what `Math.floor`,
//! `Object.keys` or `[].at` do. When a setup file, a helper or a module the
//! owner loads replaces one of them, that reading is not what the test sees,
//! so it may not earn credit (#22921).

use super::{
    classifier::ts_mask_keeping_byte_offsets, literal_eval, paths::normalized_path,
    ts_mask_literals_and_comments,
};
use std::path::Path;

/// Built-ins whose members or prototype a reading runs.
const HOLDERS: [&str; 19] = [
    "Object", "Array", "String", "Number", "Boolean", "BigInt", "Symbol", "Function", "Promise",
    "Date", "RegExp", "Error", "Map", "Set", "WeakMap", "WeakSet", "JSON", "Buffer", "Reflect",
];

/// Built-in functions that belong to no holder.
const FUNCTIONS: [&str; 7] = [
    "parseInt",
    "parseFloat",
    "isNaN",
    "isFinite",
    "encodeURI",
    "encodeURIComponent",
    "decodeURIComponent",
];

/// Names of the object every global is a member of.
const GLOBALS: [&str; 4] = ["globalThis", "global", "window", "self"];

/// Calls that write members of their first argument.
const WRITERS: [&str; 5] = [
    "assign",
    "defineProperty",
    "defineProperties",
    "setPrototypeOf",
    "spyOn",
];

/// Whether `file` is Yarn's own program or plugin, which no test loads.
pub(super) fn is_package_manager_file(file: &Path) -> bool {
    normalized_path(file)
        .split('/')
        .any(|directory| directory == ".yarn")
}

/// Whether `source` may replace a built-in for the code that runs beside it.
/// Reading one, extending its class or naming its type replaces nothing.
pub(super) fn may_replace_a_builtin(source: &str) -> bool {
    literal_eval::may_replace_math(source)
        || source.contains("addEqualityTesters")
        // The name written may stand in quotes, so this asks the text as it is.
        || writes_a_global(source)
        // Most files hold nothing to look at, so the text as written is asked
        // before comments and literals are masked.
        || replaces(source) && replaces(&ts_mask_literals_and_comments(source))
}

fn replaces(code: &str) -> bool {
    HOLDERS.iter().any(|holder| writes_a_member(code, holder))
}

/// `globalThis.parseInt = ..`, `stubGlobal("parseInt", ..)`,
/// `Object.defineProperty(window, "Map", ..)`. A test setup writes many other
/// names there (`window.matchMedia`), so the name written decides.
fn writes_a_global(source: &str) -> bool {
    let named = |at: usize, word: &str| {
        let Some(after) = source.get(at + word.len()..) else {
            return true;
        };
        let line = after.lines().next().unwrap_or("");
        // `(globalThis as any).parseInt`: the first name that is no part of a
        // cast is the one written.
        let line = match line.trim_start().strip_prefix("as ") {
            Some(cast) => cast.find(')').and_then(|end| cast.get(end..)).unwrap_or(""),
            None => line,
        };
        let name = line.trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, '(' | ')' | '.' | '?' | '[' | ',' | '"' | '\'' | '`')
        });
        let end = name
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .unwrap_or(name.len());
        let (name, rest) = name.split_at(end);
        let builtin = HOLDERS.iter().chain(&FUNCTIONS).any(|known| *known == name);
        builtin && (word == "stubGlobal" || rest.starts_with(['"', '\'', '`']) || is_written(rest))
    };
    let written: Vec<(usize, &str)> = ["stubGlobal"]
        .iter()
        .chain(&GLOBALS)
        .flat_map(|word| {
            let places = word_offsets(source, word).into_iter();
            places.map(move |at| (at, *word))
        })
        .filter(|(at, word)| named(*at, word))
        .collect();
    // "the global `parseInt`" in a comment is no code.
    !written.is_empty() && {
        let code = ts_mask_keeping_byte_offsets(source);
        written
            .into_iter()
            .any(|(at, word)| code.get(at..).is_none_or(|code| code.starts_with(word)))
    }
}

/// `Object.keys = ..`, `Array.prototype.at = ..`, `delete Array.prototype.at`,
/// `Object.assign(Array.prototype, ..)`, `globalThis.Object.keys = ..`.
fn writes_a_member(code: &str, holder: &str) -> bool {
    word_offsets(code, holder).into_iter().any(|at| {
        let (Some(before), Some(after)) = (code.get(..at), code.get(at + holder.len()..)) else {
            return true;
        };
        let before = before.trim_end();
        // A member of something else that has the same name.
        if before.ends_with('.') && !before.ends_with("..") && !behind_the_global(before) {
            return false;
        }
        let head = before.trim_end_matches(|c: char| c == '(' || c.is_whitespace());
        let handed_to_a_writer = head.len() < before.len()
            && WRITERS.iter().any(|writer| head.ends_with(writer))
            && !after.trim_start().starts_with('(')
            // `Object.assign(Object.create(null), ..)` writes a new object.
            && !(holder == "Object" && makes_an_object(after));
        let deleted = head.ends_with("delete");
        let path = after_the_path(after);
        handed_to_a_writer || path.is_some_and(|rest| deleted || is_written(rest))
    })
}

/// Whether `Object` is only asked for a new object: `Object.create(..)`, with
/// no member of the result behind it.
fn makes_an_object(after: &str) -> bool {
    let Some(arguments) = after.strip_prefix(".create(") else {
        return false;
    };
    let mut depth = 1_usize;
    let end = arguments.find(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        depth == 0
    });
    end.and_then(|end| arguments.get(end + 1..))
        .is_some_and(|rest| rest.trim_start().starts_with([',', ')']))
}

/// Where `name` stands as a whole word, also behind a dot.
fn word_offsets(code: &str, name: &str) -> Vec<usize> {
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    code.match_indices(name)
        .map(|(at, _)| at)
        .filter(|at| {
            !code.get(..*at).is_some_and(|text| text.ends_with(is_word))
                && !code
                    .get(at + name.len()..)
                    .is_some_and(|text| text.starts_with(is_word))
        })
        .collect()
}

fn behind_the_global(before: &str) -> bool {
    let holder = before.trim_end_matches(['.', '?']).trim_end();
    GLOBALS.iter().any(|name| holder.ends_with(name))
}

/// What stands behind the members read from a holder; `None` when none is.
fn after_the_path(after: &str) -> Option<&str> {
    let mut rest = after.trim_start();
    let mut members = 0_usize;
    loop {
        // `(Object as any).keys`, `(Array.prototype as any).at`
        if let Some(cast) = rest.strip_prefix("as ") {
            rest = cast.get(cast.find(')')?..)?;
        }
        rest = rest.trim_start_matches(|c: char| c == ')' || c.is_whitespace());
        if let Some(member) = rest.strip_prefix('.') {
            let member = member.trim_start();
            let end = member
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .unwrap_or(member.len());
            if end == 0 {
                break;
            }
            rest = member.get(end..)?.trim_start();
        } else if let Some(key) = rest.strip_prefix('[') {
            rest = key.get(key.find(']')? + 1..)?.trim_start();
        } else {
            break;
        }
        members += 1;
    }
    (members > 0).then_some(rest)
}

/// Whether `rest` starts with an operator that writes what stands before it.
fn is_written(rest: &str) -> bool {
    let rest = rest.trim_start_matches(|c: char| c == ')' || c.is_whitespace());
    let operator = rest
        .find(|c: char| !"+-*/%&|^?<>=".contains(c))
        .and_then(|end| rest.get(..end))
        .unwrap_or("");
    operator.ends_with('=') && !matches!(operator, "==" | "===" | "<=" | ">=")
}

#[cfg(test)]
mod tests;
