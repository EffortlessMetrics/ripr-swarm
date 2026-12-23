//! #18010: whether a bare type name can mean only one struct.
//!
//! The same-name rival climb binds a call by the receiver's written type
//! (`P { .. }.go()`, `P::make(n).go()`). That is evidence only when `P` at
//! the call is the workspace struct `P`: an alias, a renaming import, a value
//! binding or a second definition may give the name another meaning. Nothing
//! here resolves names; any such meaning in reach declines (fail closed).

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionSummary;
use crate::analysis::rust_index::RustIndex;

/// Whether some indexed file gives `name` a second meaning: a `type` alias, a
/// rename to it with `as`, a `const` or `static` of that name, or a second
/// struct, enum, union, trait or module. Read over the whole workspace,
/// because a glob import may bring any of them into the caller's scope.
pub(super) fn type_name_may_be_ambiguous(name: &str, index: &RustIndex) -> bool {
    let mut definitions = 0usize;
    for facts in index.files().values() {
        if !facts.source.contains(name) {
            continue;
        }
        let masked = mask_comments_and_strings(&facts.source);
        for at in word_starts(&masked, name) {
            match previous_words(&masked[..at]) {
                (_, "type" | "as" | "const" | "static") | ("static", "mut") => return true,
                (_, "struct" | "enum" | "union" | "trait" | "mod") => definitions += 1,
                _ => {}
            }
        }
    }
    definitions > 1
}

/// Whether the caller's own file or text may bind `name` to something other
/// than the workspace type: an import of it (or a glob) from a crate ripr
/// did not index, or, for a call form `name(..)`, a parameter, `let` or
/// pattern of that name.
pub(super) fn caller_may_rebind_type_name(
    caller: &FunctionSummary,
    name: &str,
    called: bool,
    index: &RustIndex,
) -> bool {
    if called && binds_value(&mask_comments_and_strings(&caller.body), name) {
        return true;
    }
    let Some(facts) = index.files().get(&caller.file) else {
        return true;
    };
    let masked = mask_comments_and_strings(&facts.source);
    let defines = |keyword: &str, item: &str| {
        word_starts(&masked, item).any(|at| previous_words(&masked[..at]).1 == keyword)
    };
    let defined_here = ["struct", "enum", "union"]
        .iter()
        .any(|keyword| defines(keyword, name));
    word_starts(&masked, "use").any(|at| {
        let item = masked[at + "use".len()..].split(';').next().unwrap_or("");
        let first = item
            .trim_start()
            .trim_start_matches("::")
            .split(|c: char| !is_word(c))
            .next()
            .unwrap_or("");
        let indexed = ["crate", "self", "super"].contains(&first) || defines("mod", first);
        !indexed
            && (word_starts(item, name).next().is_some() || (item.contains('*') && !defined_here))
    })
}

/// Whether `text` holds `name` where only a binding or parameter puts it: a
/// `let`, `mut` or `ref` before it, a single `:` after it, or a pattern or
/// closure position.
fn binds_value(text: &str, name: &str) -> bool {
    word_starts(text, name).any(|at| {
        let before = text[..at].trim_end();
        if matches!(previous_words(before).1, "let" | "mut" | "ref") {
            return true;
        }
        let after = text[at + name.len()..].trim_start();
        if after.starts_with(':') {
            return !after.starts_with("::");
        }
        after.starts_with([',', ')', '|', '=', '@']) && !before.ends_with([':', '>', '<', '&'])
    })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Byte offsets of `name` as a whole word in `text`.
fn word_starts<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(name).filter_map(move |(at, _)| {
        let bounded = !text[..at].chars().next_back().is_some_and(is_word)
            && !text[at + name.len()..].chars().next().is_some_and(is_word);
        bounded.then_some(at)
    })
}

/// The two whitespace-separated words that end `text`, or empty strings.
fn previous_words(text: &str) -> (&str, &str) {
    let trailing = |text: &str| {
        let start = text
            .char_indices()
            .rev()
            .find(|(_, c)| !is_word(*c))
            .map_or(0, |(at, c)| at + c.len_utf8());
        start
    };
    let text = text.trim_end();
    let last = trailing(text);
    let rest = text[..last].trim_end();
    (&rest[trailing(rest)..], &text[last..])
}
