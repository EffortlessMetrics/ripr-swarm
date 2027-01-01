//! Formatter-option branches of a `Display`/`Debug` `fmt` body (#20090).
//!
//! A `fmt` body may branch on the options of its `Formatter`:
//!
//! ```text
//! if f.width().is_none() { write!(f, "{}", self.0) } else { pad(f, ..) }
//! ```
//!
//! The `else` block runs only when the caller asked for a width. A test whose
//! every format string uses plain placeholders (`{}`, `{name}`, `{0}`, `{:?}`)
//! and which calls no workspace function that formats with options never sets
//! one, so formatting a value of the impl's type does not run a line that
//! sits wholly inside such a block, or a helper called only from there.
//!
//! Recognized guards, where `f` is the `fmt` parameter typed `&mut Formatter`:
//!
//! - `f.width().is_none()` / `f.precision().is_none()`: the `else { .. }` block;
//! - `f.width().is_some()` / `f.precision().is_some()`, and
//!   `if let Some(name) = f.width()` (or `precision`): the `then` block;
//! - `f.alternate()`, `f.sign_plus()`, `f.sign_minus()`,
//!   `f.sign_aware_zero_pad()`: the `then` block, and the `else { .. }` block
//!   of the negated `!f.alternate()` form.
//!
//! Anything else (an `else if` chain, a `match`, a guard combined with `&&`, a
//! formatter bound under another name) is not read, so the line stays reached.
//! The reading only removes reach; it never raises a class.

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::FunctionSummary;

const OPTION_QUERIES: [&str; 2] = ["width", "precision"];
const OPTION_FLAGS: [&str; 4] = [
    "alternate",
    "sign_plus",
    "sign_minus",
    "sign_aware_zero_pad",
];

/// Whether the 1-based file `line` inside `function` holds code and sits
/// wholly inside a block that runs only when a formatter option is set.
pub(super) fn line_needs_format_option(function: &FunctionSummary, line: usize) -> bool {
    let Some(at) = line.checked_sub(function.start_line) else {
        return false;
    };
    if line > function.end_line {
        return false;
    }
    option_line_flags(&function.body)
        .get(at)
        .copied()
        .unwrap_or(false)
}

/// Whether every recorded call of `callee` in `function` sits on a line that
/// runs only when a formatter option is set. No recorded call means unknown.
pub(super) fn calls_only_under_format_option(function: &FunctionSummary, callee: &str) -> bool {
    let mut sites = function.calls.iter().filter(|call| call.name == callee);
    let Some(first) = sites.next() else {
        return false;
    };
    let flags = option_line_flags(&function.body);
    std::iter::once(first).chain(sites).all(|call| {
        call.line
            .checked_sub(function.start_line)
            .and_then(|at| flags.get(at).copied())
            .unwrap_or(false)
    })
}

/// Whether `body` formats only through plain placeholders: no `{..:spec}`
/// with a spec other than `?` appears in any string literal or comment of the
/// body. A body this cannot read (masking changed its length) may set one.
pub(super) fn formats_without_options(body: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    if masked.len() != body.len() {
        return false;
    }
    let raw = body.as_bytes();
    let masked = masked.as_bytes();
    let erased = |at: usize| masked[at] != raw[at];
    let mut at = 0usize;
    while at < raw.len() {
        if raw[at] != b'{' || !erased(at) {
            at += 1;
            continue;
        }
        if raw.get(at + 1) == Some(&b'{') {
            at += 2;
            continue;
        }
        let mut end = at + 1;
        while end < raw.len() && erased(end) && !matches!(raw[end], b'}' | b'{' | b'"') {
            end += 1;
        }
        if raw.get(end) != Some(&b'}') {
            at = end.max(at + 1);
            continue;
        }
        let inner = &raw[at + 1..end];
        if let Some(colon) = inner.iter().position(|byte| *byte == b':')
            && &inner[colon + 1..] != b"?"
        {
            return false;
        }
        at = end + 1;
    }
    true
}

/// Per body line (index 0 is the function's first line): the line holds code
/// and lies wholly inside an option-only block.
fn option_line_flags(body: &str) -> Vec<bool> {
    let masked = mask_comments_and_strings(body);
    if masked.len() != body.len() {
        return Vec::new();
    }
    let bytes = masked.as_bytes();
    let Some(formatter) = formatter_param(bytes) else {
        return Vec::new();
    };
    let regions = option_regions(bytes, &formatter);
    if regions.is_empty() {
        return Vec::new();
    }
    let mut flags = Vec::new();
    let mut start = 0usize;
    for line in masked.split('\n') {
        let end = start + line.len();
        let has_code = !line.trim().is_empty();
        let inside = regions
            .iter()
            .any(|(open, close)| start > *open && end < *close);
        flags.push(has_code && inside);
        start = end + 1;
    }
    flags
}

/// The name of the parameter typed `&mut Formatter` (any path or lifetime)
/// in the signature before the body's first `{`.
fn formatter_param(bytes: &[u8]) -> Option<String> {
    let open = bytes.iter().position(|byte| *byte == b'(')?;
    let close = close_of(bytes, open)?;
    let params = std::str::from_utf8(bytes.get(open + 1..close - 1)?).ok()?;
    params.split(',').find_map(|param| {
        let (name, ty) = param.split_once(':')?;
        let name = name.trim();
        let ty: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
        let ty = ty.strip_prefix("&mut")?;
        let ty = ty.split_once('<').map_or(ty, |(head, _)| head);
        let is_formatter = ty == "Formatter" || ty.ends_with("::Formatter");
        (is_formatter && is_ident(name) && name != "_").then(|| name.to_string())
    })
}

/// Byte ranges `(open, close)` of the blocks that run only when an option is
/// set: `open` is the `{` offset, `close` the offset just past its `}`.
fn option_regions(bytes: &[u8], formatter: &str) -> Vec<(usize, usize)> {
    let mut regions = Vec::new();
    let mut at = 0usize;
    while at + 2 <= bytes.len() {
        if !whole_word_at(bytes, at, "if") {
            at += 1;
            continue;
        }
        let cond_start = at + 2;
        let Some(then_open) = block_open(bytes, cond_start) else {
            at += 1;
            continue;
        };
        let Some(then_close) = close_of(bytes, then_open) else {
            break;
        };
        let condition: String = bytes[cond_start..then_open]
            .iter()
            .filter(|byte| !byte.is_ascii_whitespace())
            .map(|byte| char::from(*byte))
            .collect();
        match guard_kind(&condition, formatter) {
            Some(Guard::Then) => regions.push((then_open, then_close)),
            Some(Guard::Else) => {
                let after = skip_ws(bytes, then_close);
                if whole_word_at(bytes, after, "else") {
                    let else_open = skip_ws(bytes, after + 4);
                    if bytes.get(else_open) == Some(&b'{')
                        && let Some(else_close) = close_of(bytes, else_open)
                    {
                        regions.push((else_open, else_close));
                    }
                }
            }
            None => {}
        }
        at = cond_start;
    }
    regions
}

enum Guard {
    Then,
    Else,
}

fn guard_kind(condition: &str, formatter: &str) -> Option<Guard> {
    for query in OPTION_QUERIES {
        let call = format!("{formatter}.{query}()");
        if condition == format!("{call}.is_none()") {
            return Some(Guard::Else);
        }
        if condition == format!("{call}.is_some()") {
            return Some(Guard::Then);
        }
        if let Some(binding) = condition
            .strip_prefix("letSome(")
            .and_then(|rest| rest.strip_suffix(&format!(")={call}")))
            && is_ident(binding)
        {
            return Some(Guard::Then);
        }
    }
    for flag in OPTION_FLAGS {
        let call = format!("{formatter}.{flag}()");
        if condition == call {
            return Some(Guard::Then);
        }
        if condition == format!("!{call}") {
            return Some(Guard::Else);
        }
    }
    None
}

/// The `{` that opens the block after an `if` condition starting at `from`:
/// the first `{` at bracket depth zero. A condition holding a `{` of its own
/// (a struct literal, a closure body) is not one of the recognized guards, so
/// a wrong split only yields a condition that does not match.
fn block_open(bytes: &[u8], from: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in bytes.get(from..)?.iter().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.checked_sub(1)?,
            b'{' if depth == 0 => return Some(from + offset),
            b';' | b'}' if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The offset just past the group that closes the bracket at `open`.
fn close_of(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in bytes.get(open..)?.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn whole_word_at(bytes: &[u8], at: usize, word: &str) -> bool {
    let end = at + word.len();
    bytes.get(at..end) == Some(word.as_bytes())
        && (at == 0 || !super::is_ident_byte(bytes[at - 1]))
        && bytes
            .get(end)
            .is_none_or(|byte| !super::is_ident_byte(*byte))
}

fn skip_ws(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && chars.all(|c| c == '_' || crate::analysis::is_name_letter(c))
}

#[cfg(test)]
mod tests;
