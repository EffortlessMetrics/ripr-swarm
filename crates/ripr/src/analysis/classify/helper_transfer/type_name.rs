//! #18010: whether a bare type name can mean only one struct.
//!
//! The same-name rival climb binds a call by the receiver's written type
//! (`P { .. }.go()`, `P::make(n).go()`). That is evidence only when `P` at
//! the call is the workspace struct `P`: an alias, a renaming import, a value
//! binding or a second definition may give the name another meaning, and a
//! trait's method may take the call. Nothing here resolves names; any such
//! meaning in reach declines (fail closed).

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionSummary;
use crate::analysis::rust_index::RustIndex;
use std::path::Path;

/// Whether some indexed file gives `name` a second meaning: a `type` alias, a
/// rename to it with `as`, a `const` or `static` of that name, a second
/// struct, enum, union, trait or module, or an enum variant some file imports
/// out of its enum. Read over the whole workspace, because a glob import may
/// bring any of them into the caller's scope; the answer is kept per name for
/// the life of the index.
pub(super) fn type_name_may_be_ambiguous(name: &str, index: &RustIndex) -> bool {
    index
        .call_identity_memos
        .memo_flag(format!("type_name_ambiguous:{name}"), || {
            type_name_may_be_ambiguous_uncached(name, index)
        })
}

fn type_name_may_be_ambiguous_uncached(name: &str, index: &RustIndex) -> bool {
    let sources = crate::analysis::test_grip_evidence::masked_index_sources(index);
    let mut definitions = 0usize;
    let mut enums = Vec::new();
    for masked in sources {
        let mut mentions = word_starts(masked, name).peekable();
        if mentions.peek().is_none() {
            continue;
        }
        enums.extend(enums_with_variant(masked, name));
        for at in mentions {
            match previous_words(&masked[..at]) {
                (_, "type" | "as" | "const" | "static") | ("static", "mut") => return true,
                (_, "struct" | "enum" | "union" | "trait" | "mod") => definitions += 1,
                _ => {}
            }
        }
    }
    definitions > 1
        || (!enums.is_empty()
            && sources
                .iter()
                .any(|masked| use_items(masked).any(|item| imports_variant(item, name, &enums))))
}

/// The `{ .. }` body of the item that starts `text`, or the rest of `text`
/// when none is found that closes. A block in the item's header, as in
/// `trait Go<const N: usize = { 3 }>` or `where [(); { N }]:`, stands inside
/// brackets and is no body.
fn braced_block(text: &str) -> Option<&str> {
    let (mut brackets, mut depth, mut open) = (0usize, 0usize, None);
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        match c {
            '{' => {
                if depth == 0 && brackets == 0 {
                    open = Some(at);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(open) = open
                {
                    return text.get(open..at);
                }
            }
            // What a block holds does not nest the header.
            _ if depth > 0 => {}
            '<' | '(' | '[' => brackets += 1,
            '>' if before == '-' => {}
            '>' | ')' | ']' => brackets = brackets.saturating_sub(1),
            _ => {}
        }
        before = c;
    }
    text.get(open.or_else(|| text.find('{'))?..)
}

/// By-value methods of the std traits that any type may have: `Into` and
/// `TryInto` for every type, `Ord` by derive.
const STD_BY_VALUE_METHODS: &[&str] = &["into", "try_into", "max", "min", "clamp"];

/// Whether a call `value.method(..)` on a value of `ty` may run a trait's
/// method and not the inherent one. Rust tries the receiver as it is before it
/// borrows it, so a trait method that takes `self` wins over an inherent
/// method that takes `&self`. Any trait of the workspace that declares the
/// name counts, whatever its receiver and whether or not it is in scope: its
/// default body, a blanket impl or an impl a macro writes adds no function of
/// `ty` to the index. An `Iterator` brings its own by-value methods. The
/// answer is kept per pair for the life of the index.
pub(super) fn trait_method_may_take_the_call(ty: &str, method: &str, index: &RustIndex) -> bool {
    if STD_BY_VALUE_METHODS.contains(&method) {
        return true;
    }
    index
        .call_identity_memos
        .memo_flag(format!("trait_declares_method:{method}"), || {
            crate::analysis::test_grip_evidence::masked_index_sources(index)
                .iter()
                .any(|masked| a_trait_declares(masked, method))
        })
        || index
            .call_identity_memos
            .memo_flag(format!("type_is_iterator:{ty}"), || {
                crate::analysis::test_grip_evidence::masked_index_sources(index)
                    .iter()
                    .any(|masked| {
                        word_starts(masked, ty).any(|at| {
                            let (name, keyword) = previous_words(&masked[..at]);
                            keyword == "for" && name.ends_with("Iterator")
                        })
                    })
            })
}

/// Whether a `trait` block of `text` declares `fn method`.
fn a_trait_declares(text: &str, method: &str) -> bool {
    word_starts(text, method).next().is_some()
        && word_starts(text, "trait").any(|at| {
            braced_block(&text[at..]).is_some_and(|body| {
                word_starts(body, method)
                    .any(|at| previous_words(before_name(&body[..at])).1 == "fn")
            })
        })
}

/// The names of the enums in `text` that have a variant `name` (over-read: a
/// variant's field types count too).
fn enums_with_variant(text: &str, name: &str) -> Vec<String> {
    word_starts(text, "enum")
        .filter_map(|at| {
            let rest = text[at + "enum".len()..].trim_start();
            let rest = rest.strip_prefix("r#").unwrap_or(rest);
            let enum_name: String = rest.chars().take_while(|c| is_word(*c)).collect();
            let body = braced_block(rest)?;
            word_starts(body, name)
                .any(|at| before_name(&body[..at]).ends_with(['{', ',', ']']))
                .then_some(enum_name)
        })
        .collect()
}

/// Whether a `use` item may bring the variant `name` into scope unqualified:
/// it names the variant or a glob, below one of `enums` or below a
/// capitalized segment (an enum may be renamed first).
fn imports_variant(item: &str, name: &str, enums: &[String]) -> bool {
    (item.contains('*') || word_starts(item, name).next().is_some())
        && item.match_indices("::").any(|(at, _)| {
            let (_, segment) = previous_words(&item[..at]);
            segment.starts_with(|c: char| c.is_uppercase())
                || enums.iter().any(|enum_name| enum_name == segment)
        })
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
    let key = format!("type_name_imported:{}:{name}", caller.file.display());
    index
        .call_identity_memos
        .memo_flag(key, || file_may_import_type_name(&caller.file, name, index))
}

/// The import half of [`caller_may_rebind_type_name`], read once per file and
/// name.
fn file_may_import_type_name(file: &Path, name: &str, index: &RustIndex) -> bool {
    let Some(facts) = index.files().get(file) else {
        return true;
    };
    let masked = mask_comments_and_strings(&facts.source);
    let defines = |keyword: &str, item: &str| {
        word_starts(&masked, item).any(|at| previous_words(&masked[..at]).1 == keyword)
    };
    let defined_here = ["struct", "enum", "union"]
        .iter()
        .any(|keyword| defines(keyword, name));
    use_items(&masked).any(|item| {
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
        let before = before_name(&text[..at]);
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

/// `text` up to a name, without trailing space or the name's raw prefix
/// (`r#P` is `P`).
fn before_name(text: &str) -> &str {
    let text = text.trim_end();
    text.strip_suffix("r#").unwrap_or(text).trim_end()
}

/// The text of every `use` item, from after the keyword to its `;`.
fn use_items(text: &str) -> impl Iterator<Item = &str> {
    word_starts(text, "use").map(|at| text[at + "use".len()..].split(';').next().unwrap_or(""))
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
        text.char_indices()
            .rev()
            .find(|(_, c)| !is_word(*c))
            .map_or(0, |(at, c)| at + c.len_utf8())
    };
    let text = before_name(text);
    let last = trailing(text);
    let rest = text[..last].trim_end();
    (&rest[trailing(rest)..], &text[last..])
}
