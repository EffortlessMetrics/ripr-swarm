//! A computed key that a loop takes from a list of names (#23682).
//!
//! ```js
//! for (const alias of ['equals', 'is']) Schema.prototype[alias] = oneOf;
//! ['open', 'close'].forEach((method) => {
//!   Object.defineProperty(WebSocket.prototype, `on${method}`, { .. });
//! });
//! ```
//!
//! The write reaches exactly those members. The text between the loop and the
//! write may only read the name; anything else that could give it another
//! value, or a comment, leaves the key unknown.

use super::{
    is_javascript_identifier_char, matching_close_offset, string_literal, top_level_items,
};

/// The members that the computed `key`, written at byte `at` of `source`,
/// may be.
pub(super) fn listed_members(source: &str, at: usize, key: &str) -> Option<Vec<String>> {
    let (before, name, after) = key_parts(key.trim())?;
    let mut end = at;
    loop {
        let found = source[..end].rfind(name)?;
        end = found;
        if !is_whole_word(source, found, name) {
            continue;
        }
        if let Some((list, inside)) = loop_over_list(source, found, name, at) {
            let between = &source[found..at];
            if !inside || between.contains("//") || between.contains("/*") {
                return None;
            }
            return names_in(list, before, after);
        }
        if !only_reads(&source[found + name.len()..]) {
            return None;
        }
    }
}

/// `k`, or the one name in `` `on${k}` `` with the text around it; either
/// under a cast.
fn key_parts(key: &str) -> Option<(&str, &str, &str)> {
    let is_name = |text: &str| {
        !text.is_empty()
            && !text.starts_with(|ch: char| ch.is_ascii_digit())
            && text.chars().all(is_javascript_identifier_char)
    };
    let key = match key.rfind('`') {
        Some(end) if key[end + 1..].trim_start().starts_with("as ") => &key[..=end],
        Some(_) => key,
        None => key.split(" as ").next().unwrap_or(key).trim_end(),
    };
    if is_name(key) {
        return Some(("", key, ""));
    }
    let inner = key.strip_prefix('`')?.strip_suffix('`')?;
    let (before, rest) = inner.split_once("${")?;
    let (name, after) = rest.split_once('}')?;
    let plain = |text: &str| !text.contains(['`', '\\']) && !text.contains("${");
    (is_name(name) && plain(before) && plain(after)).then_some((before, name, after))
}

/// Not a part of a longer name, and not a property (`x.name`).
fn is_whole_word(source: &str, at: usize, name: &str) -> bool {
    let before = source[..at].chars().next_back();
    let after = source[at + name.len()..].chars().next();
    !before.is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
        && !after.is_some_and(is_javascript_identifier_char)
}

/// The names of the list, when the name at `at` is what a loop over a written
/// list binds, and whether byte `write` is still in the code that the loop
/// runs for each of them.
fn loop_over_list<'s>(
    source: &'s str,
    at: usize,
    name: &str,
    write: usize,
) -> Option<(&'s str, bool)> {
    let head = source[..at].trim_end();
    // `for (const name of [..])`
    let declared = ["const", "let", "var"]
        .iter()
        .find_map(|keyword| head.strip_suffix(keyword));
    if let Some(open) = declared.and_then(|head| head.trim_end().strip_suffix('(')) {
        if !open.trim_end().ends_with("for") {
            return None;
        }
        let list = source[at + name.len()..].trim_start().strip_prefix("of")?;
        let list = list.trim_start().strip_prefix('[')?;
        let close = matching_close_offset(list, ']')?;
        let body = list[close + 1..].trim_start();
        let body = body.strip_prefix("as const").unwrap_or(body).trim_start();
        let body = body.strip_prefix(')')?.trim_start();
        let block = body.strip_prefix('{');
        let from = source.len() - block.unwrap_or(body).len();
        let between = source.get(from..write)?;
        let one_statement = block.is_some() || !between.contains([';', '\n']);
        return Some((&list[..close], one_statement && stays_open(between)));
    }
    // `[..].forEach((name) => ..)` and `forEach([..], function (name) { .. })`
    let head = match head.strip_suffix('(').map(str::trim_end) {
        Some(before) if !before.ends_with("forEach") => before,
        _ => head,
    };
    let unnamed = head.trim_end_matches(is_javascript_identifier_char);
    let head = match unnamed.trim_end().strip_suffix("function") {
        Some(before) => before,
        None => head.strip_suffix("function").unwrap_or(head),
    }
    .trim_end();
    let (list, from) = if let Some(callee) = head.strip_suffix('(') {
        let list = callee.trim_end().strip_suffix("forEach")?.trim_end();
        (list.strip_suffix('.')?, head.len())
    } else {
        let list = head.strip_suffix(',')?.trim_end();
        let open = list.ends_with(']').then(|| list.rfind('['))??;
        let callee = list[..open].trim_end();
        let runs = callee.strip_suffix('(')?.trim_end().ends_with("forEach");
        (runs.then_some(list)?, callee.len())
    };
    let list = list.trim_end().strip_suffix(']')?;
    let open = list.rfind('[')?;
    // `kinds['a']` is one value, no list.
    let value = list[..open].trim_end().chars().next_back();
    if value.is_some_and(|ch| is_javascript_identifier_char(ch) || matches!(ch, ')' | ']')) {
        return None;
    }
    Some((&list[open + 1..], stays_open(source.get(from..write)?)))
}

/// Whether `between` closes no bracket that it did not open.
fn stays_open(between: &str) -> bool {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in between.chars() {
        if let Some(open) = quote {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                _ if ch == open => quote = None,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return false,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    // The write itself is no text, but its key may be inside a template.
    quote.is_none_or(|open| open == '`')
}

/// Whether a use of the name with `rest` after it only reads it: `x[name]`,
/// `` `on${name}` ``, `name.length`, `f(name)`. A parameter of its own does not.
fn only_reads(rest: &str) -> bool {
    let rest = rest.trim_start();
    if rest.starts_with([']', '}', '.']) {
        return true;
    }
    if !rest.starts_with([',', ')']) {
        return false;
    }
    let Some(close) = matching_close_offset(rest, ')') else {
        return false;
    };
    let after = rest[close + 1..].trim_start();
    !after.starts_with("=>") && !after.starts_with(['{', ':'])
}

/// Each name of the list, all of them written out, with the text around it.
fn names_in(list: &str, before: &str, after: &str) -> Option<Vec<String>> {
    let mut items = top_level_items(list);
    if items.last().is_some_and(|item| item.trim().is_empty()) {
        items.pop();
    }
    if items.is_empty() {
        return None;
    }
    let member = |item: &&str| Some(format!("{before}{}{after}", string_literal(item)?));
    items.iter().map(member).collect()
}

/// Whether the descriptor `value` of `Object.defineProperty` only sets flags,
/// as in `{ enumerable: true }`: the member stays what it is.
pub(super) fn only_sets_flags(value: &str) -> bool {
    entries(value).is_some_and(|entries| {
        entries.iter().all(|(key, value)| {
            matches!(*key, "enumerable" | "configurable" | "writable")
                && matches!(*value, "true" | "false")
        })
    })
}

/// [`only_sets_flags`] for every member of `{ get: { enumerable: true }, .. }`.
pub(super) fn all_only_set_flags(value: &str) -> bool {
    entries(value).is_some_and(|entries| entries.iter().all(|(_, it)| only_sets_flags(it)))
}

/// The keys and values of an object literal without a method or a spread.
fn entries<'v>(value: &'v str) -> Option<Vec<(&'v str, &'v str)>> {
    let inner = value.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut items = top_level_items(inner);
    if items.last().is_some_and(|item| item.trim().is_empty()) {
        items.pop();
    }
    let entry = |item: &'v str| {
        let (key, value) = item.split_once(':')?;
        Some((key.trim(), value.trim()))
    };
    let entries: Option<Vec<_>> = items.into_iter().map(entry).collect();
    entries.filter(|entries| !entries.is_empty())
}
