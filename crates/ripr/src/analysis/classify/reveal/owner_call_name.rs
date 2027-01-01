//! #20336: the owner's own name in a call of the owner is not a token of the
//! changed expression.
//!
//! A function named like a method its changed return calls (`max` calling
//! `.max()`, `sum` calling `.sum()`, `count` calling `.count()`) puts that
//! method's name among the probe tokens. Every direct assertion on the
//! function spells the same word as the call head (`assert_eq!(max(&[3, 9]),
//! 9)`), so the token reading credited any exact assertion as naming the
//! changed expression. Here the owner's name counts only where it is not the
//! head of a free call of the owner: a method call (`.max()`), a bare name or
//! a path segment still count.

use super::mask_comments_and_strings;

/// True when `text` names `owner` somewhere other than as the head of a
/// free call of the owner (`owner(..)`, `path::owner(..)`,
/// `owner::<T>(..)`). Comments and string contents are masked.
pub(super) fn names_owner_outside_its_calls(text: &str, owner: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut from = 0;
    while let Some(found) = masked[from..].find(owner) {
        let start = from + found;
        let end = start + owner.len();
        from = end;
        let whole_word = (start == 0 || !is_word(bytes[start - 1]))
            && bytes.get(end).is_none_or(|byte| !is_word(*byte));
        if !whole_word {
            continue;
        }
        let method = masked[..start].trim_end().ends_with('.');
        if method || !calls_at(&masked[end..]) {
            return true;
        }
    }
    false
}

/// True when `text` holds a free call of `owner` (`owner(..)`, not
/// `.owner(..)`): a changed expression that recurses into its owner, whose
/// name there is the owner itself and still a token of the change.
pub(super) fn calls_owner(text: &str, owner: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut from = 0;
    while let Some(found) = masked[from..].find(owner) {
        let start = from + found;
        let end = start + owner.len();
        from = end;
        let whole_word = (start == 0 || !is_word(bytes[start - 1]))
            && bytes.get(end).is_none_or(|byte| !is_word(*byte));
        if whole_word && !masked[..start].trim_end().ends_with('.') && calls_at(&masked[end..]) {
            return true;
        }
    }
    false
}

/// #22721: true when `text` names `token` at least once and every whole-word
/// mention is the head of a call: a free call (`store(..)`, `store::<T>(..)`),
/// a method call (`.store(..)`) or a macro call (`store!(..)`). Comments and
/// string contents are masked. A changed expression whose token is only such
/// a head names a function there, which a test local of the same name
/// (`let mut store = Cache::new()`) does not.
pub(super) fn names_only_as_call_head(text: &str, token: &str) -> bool {
    let mentions = word_mentions(text, token);
    !mentions.is_empty() && mentions.iter().all(|rest| opens_call(rest))
}

/// #22721: true when `text` holds `token` as the head of a call of any kind
/// (free, method or macro), the only mention that can name the same
/// function as a call-head-only token of the changed expression.
pub(super) fn calls_name(text: &str, token: &str) -> bool {
    word_mentions(text, token)
        .iter()
        .any(|rest| opens_call(rest))
}

/// Whole-word mentions of `token` in `text` with comments and strings
/// masked, each as the masked text after it.
fn word_mentions(text: &str, token: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(text);
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut found = Vec::new();
    if !token.is_empty() {
        let bytes = masked.as_bytes();
        let mut from = 0;
        while let Some(offset) = masked[from..].find(token) {
            let start = from + offset;
            let end = start + token.len();
            from = end;
            if (start == 0 || !is_word(bytes[start - 1]))
                && bytes.get(end).is_none_or(|byte| !is_word(*byte))
            {
                found.push(masked[end..].to_string());
            }
        }
    }
    found
}

/// True when `rest` opens a call of the name before it: a free or method
/// call (see [`calls_at`]) or a macro call (`!` then `(`, `[` or `{`).
fn opens_call(rest: &str) -> bool {
    match rest.trim_start().strip_prefix('!') {
        Some(after) => after.trim_start().starts_with(['(', '[', '{']),
        None => calls_at(rest),
    }
}

/// True when `rest`, the text right after a name, opens that name's call:
/// optional whitespace, an optional turbofish `::<..>`, then `(`.
fn calls_at(rest: &str) -> bool {
    let mut rest = rest.trim_start();
    if let Some(after) = rest.strip_prefix("::") {
        let Some(generics) = after.trim_start().strip_prefix('<') else {
            return false;
        };
        let mut depth = 1usize;
        let mut close = None;
        for (index, ch) in generics.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return false;
        };
        rest = generics[close + 1..].trim_start();
    }
    rest.starts_with('(')
}

#[cfg(test)]
mod tests;
