//! Methods replaced by `Object.assign` onto an existing object (#19707).
//!
//! A test can replace a method on a constructed receiver without a member
//! assignment or a spy:
//!
//! ```ts
//! const service = new AppService();
//! Object.assign(service, { getHello: () => 'Hello, World!' });
//! expect(service.getHello()).toBe('Hello, World!');
//! ```
//!
//! The asserted call runs the stub, so the relation must not credit
//! `getHello`. [`instance_assign_writes`] reads every `assign(...)` call on
//! the raw text (comments and strings included, so it can only withhold)
//! whose callee is `Object.assign`, a bare `assign` (an import or alias) or
//! lodash's `_.assign`:
//!
//! - a call whose first argument is an object or array literal builds a
//!   fresh object (`Object.assign({}, defaults)`) and writes nothing the test
//!   already holds, so it is skipped;
//! - otherwise every identifier of each later object-literal argument is
//!   recorded as a replaced member name (keys included, quoted or not), and
//!   any later argument that is not an object literal (a variable, a spread,
//!   a call) or a literal holding a spread or a computed key names no member,
//!   so any method may be replaced;
//! - `Object.assign` read without a call (`const put = Object.assign`) may be
//!   called under another name, so any method may be replaced;
//! - an argument list holding a comment marker (`//`, `/*`) or longer than
//!   the scan bound replaces any method, because its split is not trusted.

use super::classifier::balanced_close_offset;
use super::prototype_write_guard::PrototypeWrites;
use super::related_tests::is_javascript_identifier_char;
use super::tests_extract::second_argument_literal;

const MAX_ARGUMENT_BYTES: usize = 8192;

/// The member writes `source` makes through `assign` calls onto an object it
/// already holds, in the shape of the prototype guard's result: `named` for
/// members an object-literal source lists, `dynamic` when any member may be
/// written.
pub(crate) fn instance_assign_writes(source: &str) -> PrototypeWrites {
    let mut writes = PrototypeWrites::default();
    for (idx, _) in source.match_indices("assign") {
        let before = &source[..idx];
        let after = &source[idx + "assign".len()..];
        if before
            .chars()
            .next_back()
            .is_some_and(is_javascript_identifier_char)
            || after
                .chars()
                .next()
                .is_some_and(is_javascript_identifier_char)
        {
            continue;
        }
        let qualifier = qualifier(before);
        if !matches!(qualifier, None | Some("Object") | Some("_")) {
            continue;
        }
        let Some(args) = after.trim_start().strip_prefix('(') else {
            if qualifier == Some("Object") {
                writes.dynamic = true;
            }
            continue;
        };
        let Some(end) = balanced_close_offset(args) else {
            writes.dynamic = true;
            continue;
        };
        if end > MAX_ARGUMENT_BYTES {
            writes.dynamic = true;
            continue;
        }
        let arguments = top_level_arguments(&args[..end]);
        let Some((target, sources)) = arguments.split_first() else {
            continue;
        };
        if target.trim_start().starts_with(['{', '[']) {
            continue;
        }
        // The argument split tracks quotes but not comments, so an
        // apostrophe in a comment can merge a variable source into a literal
        // one. A call holding a comment marker names no member it can trust.
        let call_text = &args[..end];
        if call_text.contains("/*") || call_text.contains("//") {
            writes.dynamic = true;
            continue;
        }
        for source_argument in sources {
            // A spread or a computed key (`{ ...stubs }`, `{ [name]: f }`)
            // names no member; a `[` elsewhere in the literal can only
            // withhold.
            if !source_argument.trim_start().starts_with('{')
                || source_argument.contains("...")
                || source_argument.contains('[')
            {
                writes.dynamic = true;
                continue;
            }
            for token in source_argument.split(|ch: char| !is_javascript_identifier_char(ch)) {
                if !token.is_empty() && !writes.named.iter().any(|name| name == token) {
                    writes.named.push(token.to_string());
                }
            }
        }
    }
    writes
}

/// The members `source` writes by a string-literal key through
/// `defineProperty(target, 'm', ..)` or `Reflect.set(target, 'm', ..)`, as
/// `Target.m` with the last name of the target (`lib.Cart` gives `Cart.m`).
/// A target that is not a plain path names nothing, and neither does a
/// prototype, which `prototype_write_guard` reads.
pub(crate) fn literal_key_writes(source: &str) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    for callee in ["defineProperty", "Reflect.set"] {
        for (idx, _) in source.match_indices(callee) {
            let Some(args) = source[idx + callee.len()..].trim_start().strip_prefix('(') else {
                continue;
            };
            let Some(end) = balanced_close_offset(args).filter(|end| *end <= MAX_ARGUMENT_BYTES)
            else {
                continue;
            };
            let arguments = &args[..end];
            if let Some(member) = second_argument_literal(arguments)
                && let Some(target) = top_level_arguments(arguments)
                    .first()
                    .and_then(|target| last_path_name(target))
                && target != "prototype"
            {
                let entry = format!("{target}.{member}");
                if !named.contains(&entry) {
                    named.push(entry);
                }
            }
        }
    }
    named
}

/// The last name of `target` when it is a plain path (`Cart`, `lib.Cart`, and
/// `lib` for the default export `lib.default`),
/// also in parentheses and under a cast (`(Cart as any)`).
fn last_path_name(target: &str) -> Option<&str> {
    let target = target.trim().trim_start_matches('(').trim_end_matches(')');
    let path = target.split(" as ").next()?.trim().trim_end_matches('!');
    let path = path.strip_suffix(".default").unwrap_or(path);
    path.chars()
        .all(|ch| is_javascript_identifier_char(ch) || ch == '.')
        .then(|| path.rsplit('.').next())
        .flatten()
        .filter(|name| !name.is_empty())
}

/// The identifier `before` (the text ahead of `assign`) qualifies it with,
/// `Some("")` for a member access through anything but a plain identifier,
/// or `None` when `assign` is not reached through a `.`.
fn qualifier(before: &str) -> Option<&str> {
    let before = before.trim_end();
    let before = before.strip_suffix('.')?.trim_end();
    let before = before.strip_suffix('?').unwrap_or(before);
    let len: usize = before
        .chars()
        .rev()
        .take_while(|ch| is_javascript_identifier_char(*ch))
        .map(char::len_utf8)
        .sum();
    let name = &before[before.len() - len..];
    if before[..before.len() - len].trim_end().ends_with('.') {
        return Some("");
    }
    Some(name)
}

/// The top-level, comma-separated arguments of `args`.
fn top_level_arguments(args: &str) -> Vec<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0;
    let mut arguments = Vec::new();
    for (offset, ch) in args.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                arguments.push(&args[start..offset]);
                start = offset + 1;
            }
            _ => {}
        }
    }
    if !args[start..].trim().is_empty() {
        arguments.push(&args[start..]);
    }
    arguments
}

#[cfg(test)]
mod tests;
