//! Whether a file may put other code in place of a built-in.
//!
//! A reading that runs both versions of an owner knows what `Math.floor`,
//! `Object.keys` or `[].at` do. When a setup file, a helper or a module the
//! owner loads replaces one of them, that reading is not what the test sees,
//! so it may not earn credit (#22921).

use super::{literal_eval, ts_mask_literals_and_comments};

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
    ["stubGlobal"].iter().chain(&GLOBALS).any(|word| {
        word_offsets(source, word)
            .into_iter()
            .any(|at| named(at, word))
    })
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
            && !after.trim_start().starts_with('(');
        let deleted = head.ends_with("delete");
        let path = after_the_path(after);
        handed_to_a_writer || path.is_some_and(|rest| deleted || is_written(rest))
    })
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
mod tests {
    use super::may_replace_a_builtin;

    #[test]
    fn a_write_to_a_builtin_is_seen() {
        for source in [
            "Math.floor = () => 0;",
            "Object.keys = () => [];",
            "Array.prototype.at = function () { return 1; };",
            "Array.prototype['at'] = other;",
            "(Array.prototype as any).at = other;",
            "(Object as any).keys = () => [];",
            "delete Array.prototype.at;",
            "Object.assign(Array.prototype, { at: other });",
            "Object.defineProperty(String.prototype, 'trim', { value: other });",
            "vi.spyOn(JSON, 'stringify').mockReturnValue('x');",
            "globalThis.parseInt = () => 1;",
            "(globalThis as any).parseInt = () => 1;",
            "globalThis.Object.keys = other;",
            "vi.stubGlobal('parseInt', () => 1);",
            "vi.stubGlobal('Map', Other);",
            "Object.defineProperty(globalThis, 'Map', { value: Other });",
            "expect.addEqualityTesters([same]);",
        ] {
            assert!(may_replace_a_builtin(source), "{source}");
        }
    }

    #[test]
    fn a_read_of_a_builtin_replaces_nothing() {
        for source in [
            "const keys = Object.keys(value);",
            "const same = Object.keys(a).length === 1;",
            "const copy = Object.assign({}, value);",
            "const size: Array<number> = [];",
            "const slice = Array.prototype.slice.call(list);",
            "class Known extends Error {}",
            "if (value instanceof Map) {}",
            "const at = (Array.isArray(a)) => 1;",
            "// Object.keys = other",
            "const text = 'Object.keys = other';",
            "const width = window.innerWidth >= 3;",
            "options.Object.keys = 1;",
            "window.matchMedia = () => ({ matches: false });",
            "Object.defineProperty(window, 'matchMedia', { value: other });",
            "vi.stubGlobal('fetch', fake);",
            "const whole = globalThis.parseInt(text) === 3;",
        ] {
            assert!(!may_replace_a_builtin(source), "{source}");
        }
    }
}
