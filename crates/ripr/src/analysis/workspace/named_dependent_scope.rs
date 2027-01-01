//! Named dependent-scope admission helpers (#6919).
//!
//! The full diff index disables crate-root macro routing when any indexed file
//! uses lexical fallback or composes modules through an unreadable edge. The
//! name-admitted path withholds files until admission, so these signals must be
//! recovered from withheld bytes and from the same lexical superset the full
//! index uses for `include!` / `#[path]` / `#[cfg_attr]` composition.

use crate::analysis::syntax::parse_clean_source_file;

/// For `bytes` that would land in the main index with `used_lexical_fallback`,
/// whether they may mount a file ripr then cannot place
/// ([`unparsed_file_may_mount`]); `None` for a file that parses. Invalid UTF-8
/// and parser rejection match [`crate::analysis::facts::build`]'s adapter
/// summarize path without extracting file facts.
pub(crate) fn unparsed_source_may_mount(bytes: &[u8]) -> Option<bool> {
    // Read the file as the index and rustc do: a leading byte-order mark is
    // dropped, so it is not a parse error that disables routing.
    let source = crate::analysis::facts::rust_source_text(bytes);
    if source.not_utf8 {
        return Some(true);
    }
    // #13754: whether the decoded text parses cleanly is pure in that text,
    // and a narrowed run asks it of every withheld file on every save; a
    // long-lived server keeps the answer.
    static KEPT: std::sync::LazyLock<
        crate::analysis::process_text_memo::ProcessTextMemo<(), bool>,
    > = std::sync::LazyLock::new(Default::default);
    crate::analysis::process_text_memo::kept_by_text(
        &KEPT,
        &source.text,
        |_| 1,
        || parse_clean_source_file(&source.text).is_none(),
    )
    .then(|| unparsed_file_may_mount(&source.text))
}

/// Whether a file that did not parse may mount another one (#23182): it
/// composes modules, or a `mod` is not followed by the brace of an inline
/// module. Comments and strings count, since its quotes may not pair.
pub(crate) fn unparsed_file_may_mount(source: &str) -> bool {
    composes_modules(source.as_bytes())
        || source.match_indices("mod").any(|(at, word)| {
            let word_boundary = |ch: Option<char>| {
                !ch.is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
            };
            let after = source.get(at + word.len()..).unwrap_or_default();
            word_boundary(
                source
                    .get(..at)
                    .and_then(|before| before.chars().next_back()),
            ) && word_boundary(after.chars().next())
                && after.chars().find(|ch| matches!(ch, ';' | '{')) != Some('{')
        })
}

/// Lexical superset: `include !`, `# [ path ..]`, comments in the attribute
/// head, non-ASCII / vertical-tab gap whitespace, any `path` attribute, and any
/// `cfg_attr` that may say `path` ([`attribute_may_say_path`], including
/// `#[cfg_attr(.., path = "..")]` with no static target).
pub(crate) fn composes_modules(bytes: &[u8]) -> bool {
    let after_space = |at: usize| skip_gap_whitespace(bytes, at);
    let word_at = |at: usize, word: &[u8]| {
        bytes.get(at..at + word.len()) == Some(word)
            && bytes
                .get(at + word.len())
                .is_none_or(|next| !is_identifier_byte(*next))
    };
    (0..bytes.len()).any(|at| {
        let starts_word = at == 0 || !is_identifier_byte(bytes[at - 1]);
        if starts_word && word_at(at, b"include") {
            return bytes.get(after_space(at + b"include".len())) == Some(&b'!');
        }
        if bytes[at] != b'#' {
            return false;
        }
        let mut next = after_space(at + 1);
        if bytes.get(next) == Some(&b'!') {
            next = after_space(next + 1);
        }
        next = skip_attribute_head_comments(bytes, next);
        if bytes.get(next) != Some(&b'[') {
            return false;
        }
        next = skip_attribute_head_comments(bytes, after_space(next + 1));
        // The parser accepts a leading path separator and raw identifiers.
        if bytes.get(next..next + 2) == Some(b"::") {
            next = skip_attribute_head_comments(bytes, next + 2);
        }
        if bytes.get(next..next + 2) == Some(b"r#") {
            next += 2;
        }
        word_at(next, b"path")
            || (word_at(next, b"cfg_attr") && attribute_may_say_path(&bytes[next..]))
    })
}

/// Whether the attribute whose text after the opening bracket `rest` starts
/// with may hold the word `path` outside a string, without which a `cfg_attr`
/// loads no file (`#[cfg_attr(ci, serial)]`, #23263). A character literal, a
/// comment or a missing bracket is not read and counts.
fn attribute_may_say_path(rest: &[u8]) -> bool {
    let mut depth = 0usize;
    let mut at = 0;
    while let Some(byte) = rest.get(at) {
        match byte {
            b'"' => {
                at += 1;
                while let Some(inner) = rest.get(at).filter(|inner| **inner != b'"') {
                    at += if *inner == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' | b'/' => return true,
            b'(' | b'[' | b'{' => depth += 1,
            b']' if depth == 0 => return false,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if is_identifier_byte(*byte) => {
                let word = rest[at..]
                    .iter()
                    .take_while(|byte| is_identifier_byte(**byte))
                    .count();
                if &rest[at..at + word] == b"path" {
                    return true;
                }
                at += word;
                if matches!(&rest[at - word..at], b"r" | b"br" | b"cr") {
                    match raw_string_end(rest, at) {
                        RawString::EndsAt(end) => at = end,
                        RawString::Open => return true,
                        RawString::NotOne => {}
                    }
                }
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    true
}

/// What follows an `r`, `br` or `cr` in an attribute.
enum RawString {
    /// A raw string that ends before this byte.
    EndsAt(usize),
    /// A raw string with no end.
    Open,
    /// Something else, such as the raw identifier `r#path`.
    NotOne,
}

/// The raw string whose hashes or quote start at byte `at` of `rest`.
fn raw_string_end(rest: &[u8], at: usize) -> RawString {
    let hashes = rest[at..].iter().take_while(|byte| **byte == b'#').count();
    let start = at + hashes + 1;
    if rest.get(start - 1) != Some(&b'"') {
        return RawString::NotOne;
    }
    (start..rest.len())
        .find(|end| {
            rest[*end] == b'"'
                && rest[end + 1..]
                    .iter()
                    .take(hashes)
                    .filter(|byte| **byte == b'#')
                    .count()
                    == hashes
        })
        .map_or(RawString::Open, |end| RawString::EndsAt(end + 1 + hashes))
}

fn skip_attribute_head_comments(bytes: &[u8], mut at: usize) -> usize {
    loop {
        at = skip_gap_whitespace(bytes, at);
        if bytes.get(at..at + 2) == Some(b"//") {
            at += 2;
            while bytes.get(at).is_some_and(|byte| *byte != b'\n') {
                at += 1;
            }
            continue;
        }
        if bytes.get(at..at + 2) == Some(b"/*") {
            at += 2;
            let mut depth = 1usize;
            while depth > 0 {
                match bytes.get(at..at + 2) {
                    Some(b"/*") => {
                        depth += 1;
                        at += 2;
                    }
                    Some(b"*/") => {
                        depth -= 1;
                        at += 2;
                    }
                    Some(_) => at += 1,
                    None => return bytes.len(),
                }
            }
            continue;
        }
        break;
    }
    at
}

fn skip_gap_whitespace(bytes: &[u8], mut at: usize) -> usize {
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == 0x0B || byte.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        let limit = std::cmp::min(at + 4, bytes.len());
        let subslice = &bytes[at..limit];
        let valid_str = match std::str::from_utf8(subslice) {
            Ok(text) => text,
            Err(err) => {
                let valid_len = err.valid_up_to();
                if valid_len == 0 {
                    break;
                }
                match std::str::from_utf8(&subslice[..valid_len]) {
                    Ok(text) => text,
                    Err(_) => break,
                }
            }
        };
        let Some(ch) = valid_str.chars().next() else {
            break;
        };
        if ch.is_whitespace() && !ch.is_ascii() {
            at += ch.len_utf8();
            continue;
        }
        break;
    }
    at
}

fn is_identifier_byte(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric() || byte >= 0x80
}

#[cfg(test)]
mod tests;
