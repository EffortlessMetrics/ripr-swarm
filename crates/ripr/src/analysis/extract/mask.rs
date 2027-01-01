//! Shared comment/string masking for the lexical extractors.
//!
//! `extract_call_facts` and `extract_literal_facts` scan raw source text,
//! so commented-out calls and numbers would otherwise become live
//! evidence. `mask_comments_and_strings` erases line comments, block
//! comments (nested, as Rust permits), plain string literals, character
//! literals, and raw strings (any hash count, with the `r`, `br`, `cr`
//! prefixes) from the text while preserving every newline and the total
//! byte layout, so line attribution in the extractors stays exact.
//! Byte/C string prefixes (`b"`, `c"`) open plain strings and are masked
//! the same way. Character literals need their own state because a
//! literal like `'"'` contains a double quote: without it, that quote
//! would open a string that never closes on the same line and cascade
//! masking to the end of the body. The opening quote is recognized with
//! a bounded lookahead for its closing quote, which keeps lifetime
//! apostrophes (`'static`, `'a`) in code. Plain strings and raw strings
//! legitimately span lines and keep masking across newlines (#3728
//! round-5 review, devin); an unterminated plain-string quote therefore
//! masks the remainder of the body — the fail-closed direction (evidence
//! is dropped, never fabricated), and the input contract is Rust source,
//! where an unterminated quote is malformed (#3728 round-6 review).
//! Character literals stay bounded by their lookahead close.

/// The masking states. `RawStr` carries the opening hash count.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MaskState {
    Code,
    LineComment,
    BlockComment,
    Str,
    RawStr,
}

/// Position of the closing quote for the character literal opening at
/// Position of the closing quote for the character literal opening at
/// `quote_index`, or `None` when the apostrophe opens something else —
/// a lifetime (`'a`, `'static`), a loop label (`'outer:`), or an
/// unpaired character. Recognition is syntactic: identifier-like
/// content is a character literal only when a single character is
/// followed immediately by the closing quote (`'x'`, `'7'`); longer
/// runs, or the content character followed by anything else, are
/// lifetimes or labels and stay code. Escape forms (`'\n'`, `'\''`,
/// `'\u{1F600}'`) are scanned within a bounded window, an escape
/// consuming the escaped byte. A `\u{..}` escape may exceed that
/// window because Rust allows underscores between its hex digits
/// (#20160), so it is scanned through its closing brace instead,
/// bounded by the end of the line.
pub(in crate::analysis) fn char_literal_close(bytes: &[u8], quote_index: usize) -> Option<usize> {
    let content = *bytes.get(quote_index + 1)?;
    if content == b'\'' || content == b'\n' {
        // An empty or line-breaking pair is not a character literal.
        return None;
    }
    if content.is_ascii_alphanumeric() || content == b'_' {
        let closing = *bytes.get(quote_index + 2)?;
        if closing == b'\'' {
            return Some(quote_index + 2);
        }
        // Identifier content followed by anything else is a lifetime
        // (`'static`), a label (`'outer:`), or a lifetime in a generic
        // parameter list (`'a>`) — never a character literal.
        return None;
    }
    if content == b'\\' {
        // #20160: underscores inside `\u{..}` can push a valid literal
        // past the bounded window below, so scan that escape through
        // its closing brace (bounded by the line end) and require the
        // closing quote immediately after it.
        if bytes.get(quote_index + 2) == Some(&b'u') && bytes.get(quote_index + 3) == Some(&b'{') {
            let mut cursor = quote_index + 4;
            let mut digits = 0usize;
            while cursor < bytes.len() {
                match bytes[cursor] {
                    b'}' => {
                        if digits == 0 {
                            return None;
                        }
                        return (bytes.get(cursor + 1) == Some(&b'\'')).then_some(cursor + 1);
                    }
                    b'\n' => return None,
                    byte if byte.is_ascii_hexdigit() => {
                        digits += 1;
                        cursor += 1;
                    }
                    b'_' => cursor += 1,
                    _ => return None,
                }
            }
            return None;
        }
        let mut cursor = quote_index + 1;
        let limit = quote_index + 13;
        while cursor < bytes.len() && cursor <= limit {
            match bytes[cursor] {
                b'\'' => return Some(cursor),
                b'\\' => cursor += 2,
                b'\n' => return None,
                _ => cursor += 1,
            }
        }
        return None;
    }
    // One non-ASCII character (`'é'`, `'→'`) spans its whole UTF-8 sequence.
    let width = match content {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        // Single-byte punctuation content (`'('`, `' '`, `'"'`).
        _ => 1,
    };
    let closing = quote_index + 1 + width;
    (bytes.get(closing) == Some(&b'\'')).then_some(closing)
}

/// Hash count of the raw-string prefix ending just before the quote at
/// `quote_index` (`r"`, `r#"`, `cr##"` ...), or `None` when the quote
/// does not close a raw-string prefix. The prefix must begin at an
/// identifier boundary, so a trailing `r` inside a longer identifier
/// (`timer"..."`) never opens a raw string.
fn raw_hashes_before_quote(bytes: &[u8], quote_index: usize) -> Option<usize> {
    let mut back = quote_index;
    let mut hashes = 0usize;
    while back > 0 && bytes[back - 1] == b'#' {
        back -= 1;
        hashes += 1;
    }
    if back == 0 || bytes[back - 1] != b'r' {
        return None;
    }
    // The char literal `'r'` ends in the same shape as a raw prefix; a
    // quote before the `r` proves it is a character literal.
    if back >= 2 && bytes[back - 2] == b'\'' {
        return None;
    }
    if back >= 2 {
        let before = bytes[back - 2];
        // `br` and `cr` are raw prefixes; any other identifier character
        // means the `r` merely ends a longer identifier.
        if before.is_ascii_alphanumeric() && before != b'b' && before != b'c' {
            return None;
        }
    }
    Some(hashes)
}

/// Position of the last closing `#` (the closing quote when there is
/// none) of the raw string whose opening quote is at `quote_index`, or
/// `None` when that quote opens no raw string or the raw string is never
/// closed. For structural scanners that track plain strings themselves:
/// a raw string's inner `"` and `\` are content (#7990).
pub(in crate::analysis) fn raw_string_close(bytes: &[u8], quote_index: usize) -> Option<usize> {
    if bytes.get(quote_index) != Some(&b'"') {
        return None;
    }
    let hashes = raw_hashes_before_quote(bytes, quote_index)?;
    (quote_index + 1..bytes.len()).find_map(|at| {
        let close = at + hashes;
        (bytes[at] == b'"'
            && bytes
                .get(at + 1..=close)
                .is_some_and(|tail| tail.iter().all(|&byte| byte == b'#')))
        .then_some(close)
    })
}

/// Erase comment and string contents from `text`: every masked byte
/// becomes a space, newlines (wherever they occur) survive, and total
/// length is preserved, so downstream line-based extraction keeps exact
/// line attribution.
pub(crate) fn mask_comments_and_strings(text: &str) -> String {
    if !(MEMO_MIN_BYTES..=MEMO_MAX_BYTES).contains(&text.len()) {
        return mask_with_char_literals(text).0;
    }
    MASK_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some(at) = memo.iter().position(|(source, _)| **source == *text) {
            let hit = memo.remove(at);
            let masked = hit.1.to_string();
            memo.push(hit);
            return masked;
        }
        #[cfg(test)]
        MASK_MEMO_MISSES.with(|misses| misses.set(misses.get() + 1));
        let masked = mask_with_char_literals(text).0;
        if memo.len() >= MEMO_CAPACITY {
            memo.remove(0);
        }
        memo.push((std::rc::Rc::from(text), std::rc::Rc::from(masked.as_str())));
        masked
    })
}

/// Whole-file callers mask the same few files once per probe or per
/// assertion; below this size a scan is cheaper than the lookup. The memo is
/// content-compared and works on every thread, unlike the run-scoped
/// `syntax::run_memo`, which workers run without (`facts/build.rs` summarizes
/// files on rayon threads). It compares bytes instead of hashing the file on
/// every call.
const MEMO_MIN_BYTES: usize = 16 * 1024;

/// Larger inputs are scanned every time, so a long-lived thread (the LSP
/// analysis thread) holds at most `MEMO_CAPACITY` × 2 × this many bytes.
const MEMO_MAX_BYTES: usize = 2 * 1024 * 1024;

/// How many recent whole files [`mask_comments_and_strings`] remembers per
/// thread, least recent first. Analysis alternates between an owner's file
/// and its test files, so one slot would thrash.
const MEMO_CAPACITY: usize = 8;

type MaskMemo = Vec<(std::rc::Rc<str>, std::rc::Rc<str>)>;

thread_local! {
    static MASK_MEMO: std::cell::RefCell<MaskMemo> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    static MASK_MEMO_MISSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`mask_comments_and_strings`] of a text cut out of a larger one (a call
/// argument), only when the cut leaves no string or block comment open. A
/// fragment that opens one it never closes (a comma split inside a comment)
/// would mask everything after the opening, so it reads `None` and the caller
/// keeps the raw text (#19606).
pub(crate) fn mask_closed_fragment(text: &str) -> Option<String> {
    let scanned = scan(text);
    scanned.terminated.then_some(scanned.masked)
}

/// [`mask_comments_and_strings`], plus the byte range of every character
/// literal it masked in code (quote to closing quote, inclusive), so a
/// caller can read char and byte literals back from the original text.
pub(crate) fn mask_with_char_literals(text: &str) -> (String, Vec<(usize, usize)>) {
    let scanned = scan(text);
    (scanned.masked, scanned.char_literals)
}

/// [`mask_comments_and_strings`], plus how many `"` the same scan read as
/// a string delimiter: an opening or closing quote of a plain or raw
/// string. A quote inside a comment, a character literal or a string
/// escape is content, never a delimiter, so it cannot make a line
/// fragment look string-unbalanced (#7130 review: the unbalanced-fragment
/// fallback of an identity reader must not fire on commented quotes).
pub(crate) fn mask_with_string_delimiter_quotes(text: &str) -> (String, usize) {
    let scanned = scan(text);
    (scanned.masked, scanned.string_quotes)
}

/// Every terminated plain or raw string literal in `text`, as the byte
/// offsets of its opening and closing delimiter quotes and whether it is a
/// raw string, read by the same scan: a quote inside a comment (nested
/// block comments included), a character literal or an escape never opens
/// or closes one. The contents are `text[open + 1..close]`, escapes left
/// unprocessed. An unterminated string is left out.
pub(crate) fn string_literal_spans(text: &str) -> Vec<(usize, usize, bool)> {
    scan(text).string_spans
}

/// Masked code and string delimiter spans from the same lexical pass.
pub(crate) fn mask_with_string_spans(text: &str) -> (String, Vec<(usize, usize, bool)>) {
    let scanned = scan(text);
    (scanned.masked, scanned.string_spans)
}

/// Byte offset of the `//` that opens each actual line comment in `text`, in
/// order, read by the same scan: a `//` inside a string, a character literal,
/// a block comment or another line comment never opens one.
pub(crate) fn line_comment_starts(text: &str) -> Vec<usize> {
    scan(text).line_comment_starts
}

/// Source spans whose whitespace affects Rust expression identity.
pub(crate) struct RustIdentitySpans {
    /// Inclusive quote ranges whose contents remain literal data.
    pub literal_ranges: Vec<(usize, usize)>,
    /// Byte offsets of LF characters ending actual line comments.
    pub line_comment_ends: Vec<usize>,
}

/// Inclusive literal quote ranges and LF offsets ending actual line comments,
/// from the shared lexical scanner. Quotes or `//` inside another comment or
/// literal cannot introduce an identity boundary.
pub(crate) fn rust_identity_spans(text: &str) -> RustIdentitySpans {
    let scanned = scan(text);
    let mut ranges = scanned.char_literals;
    ranges.extend(
        scanned
            .string_spans
            .into_iter()
            .map(|(open, close, _)| (open, close)),
    );
    ranges.sort_unstable();
    RustIdentitySpans {
        literal_ranges: ranges,
        line_comment_ends: scanned.line_comment_ends,
    }
}

/// What one [`scan`] pass reads from a text.
struct Scanned {
    /// The masked text, byte layout preserved.
    masked: String,
    /// Byte ranges of the character literals masked in code.
    char_literals: Vec<(usize, usize)>,
    /// How many `"` were string delimiters.
    string_quotes: usize,
    /// Delimiter offsets of every terminated string literal, and whether
    /// it is raw.
    string_spans: Vec<(usize, usize, bool)>,
    /// LF offsets at which a line comment returns to code.
    line_comment_ends: Vec<usize>,
    /// Byte offsets of the `//` opening each actual line comment.
    line_comment_starts: Vec<usize>,
    /// Whether the scan ended in code or a line comment: no string or block
    /// comment was left open at the end of the text.
    terminated: bool,
}

/// One pass over `text` producing the masked output, the byte ranges of
/// the character literals it masked, the string-delimiter quote count and
/// the delimiter offsets of every terminated string literal and the LF offsets
/// at which line comments return to code.
fn scan(text: &str) -> Scanned {
    crate::analysis::work_counts::record_rust_text_read(text.len());
    // Only `/` (comments), `"` (strings) and `'` (character literals) change
    // anything: a text with none of them is its own masked form. The
    // lexical assertion readers mask many short quote-free fragments per
    // assertion, so the per-byte state machine is skipped for them (#10363).
    if is_quote_free(text) {
        return Scanned {
            masked: text.to_string(),
            char_literals: Vec::new(),
            string_quotes: 0,
            string_spans: Vec::new(),
            line_comment_ends: Vec::new(),
            line_comment_starts: Vec::new(),
            terminated: true,
        };
    }
    scan_bytewise(text)
}

/// Whether `text` holds none of the bytes masking can change: `/` opens a
/// comment, `"` a string and `'` a character literal.
fn is_quote_free(text: &str) -> bool {
    !text
        .as_bytes()
        .iter()
        .any(|byte| matches!(byte, b'/' | b'"' | b'\''))
}

/// The full masking state machine behind [`scan`].
fn scan_bytewise(text: &str) -> Scanned {
    let mut char_literals = Vec::new();
    let mut string_quotes = 0usize;
    let mut string_spans = Vec::new();
    let mut line_comment_ends = Vec::new();
    let mut line_comment_starts = Vec::new();
    let mut string_open = 0usize;
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(text.len());
    let mut state = MaskState::Code;
    let mut block_depth = 0usize;
    let mut raw_hashes = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        match state {
            MaskState::Code => {
                if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
                    state = MaskState::LineComment;
                    line_comment_starts.push(index);
                    out.push(b' ');
                    out.push(b' ');
                    index += 2;
                    continue;
                }
                if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
                    state = MaskState::BlockComment;
                    block_depth = 1;
                    out.push(b' ');
                    out.push(b' ');
                    index += 2;
                    continue;
                }
                if byte == b'"' {
                    if let Some(hashes) = raw_hashes_before_quote(bytes, index) {
                        raw_hashes = hashes;
                        state = MaskState::RawStr;
                    } else {
                        state = MaskState::Str;
                    }
                    string_open = index;
                    string_quotes += 1;
                    out.push(b' ');
                    index += 1;
                    continue;
                }
                if byte == b'\''
                    && let Some(close) = char_literal_close(bytes, index)
                {
                    char_literals.push((index, close));
                    // Mask the whole character literal, delimiters
                    // included, so its contents never become evidence.
                    while index <= close {
                        out.push(b' ');
                        index += 1;
                    }
                    continue;
                }
                out.push(byte);
                index += 1;
            }
            MaskState::LineComment => {
                if byte == b'\n' {
                    line_comment_ends.push(index);
                    state = MaskState::Code;
                    out.push(b'\n');
                } else {
                    out.push(b' ');
                }
                index += 1;
            }
            MaskState::BlockComment => {
                if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
                    block_depth += 1;
                    out.push(b' ');
                    out.push(b' ');
                    index += 2;
                    continue;
                }
                if byte == b'*' && bytes.get(index + 1) == Some(&b'/') {
                    block_depth = block_depth.saturating_sub(1);
                    out.push(b' ');
                    out.push(b' ');
                    index += 2;
                    if block_depth == 0 {
                        state = MaskState::Code;
                    }
                    continue;
                }
                if byte == b'\n' {
                    out.push(b'\n');
                } else {
                    out.push(b' ');
                }
                index += 1;
            }
            MaskState::Str => {
                if byte == b'\\' {
                    out.push(b' ');
                    if let Some(&next) = bytes.get(index + 1) {
                        out.push(if next == b'\n' { b'\n' } else { b' ' });
                        index += 2;
                    } else {
                        index += 1;
                    }
                    continue;
                }
                if byte == b'"' {
                    state = MaskState::Code;
                    string_spans.push((string_open, index, false));
                    string_quotes += 1;
                    out.push(b' ');
                    index += 1;
                    continue;
                }
                if byte == b'\n' {
                    // Ordinary Rust string literals may span lines; stay in
                    // `Str` and keep the newline so masked output preserves
                    // the line layout of the string's contents, matching
                    // `RawStr`. (#3728 round-5 review, devin: closing the
                    // state here exposed multiline-string contents as code
                    // downstream — the phantom-shadow direction.)
                    out.push(b'\n');
                } else {
                    out.push(b' ');
                }
                index += 1;
            }
            MaskState::RawStr => {
                if byte == b'"' {
                    let mut closing = 0usize;
                    while let Some(&b'#') = bytes.get(index + 1 + closing) {
                        closing += 1;
                    }
                    if closing >= raw_hashes {
                        // Only the opening delimiter's hash count belongs
                        // to this literal; surplus hashes remain code.
                        string_spans.push((string_open, index, true));
                        string_quotes += 1;
                        out.extend(std::iter::repeat_n(b' ', raw_hashes + 1));
                        index += raw_hashes + 1;
                        state = MaskState::Code;
                        continue;
                    }
                }
                if byte == b'\n' {
                    out.push(b'\n');
                } else {
                    out.push(b' ');
                }
                index += 1;
            }
        }
    }
    // Masking only replaces whole characters with spaces (span edges are
    // character boundaries), so the output is always valid UTF-8; the
    // fallback keeps the input rather than panicking on a defect.
    Scanned {
        masked: String::from_utf8(out).unwrap_or_else(|_| text.to_string()),
        char_literals,
        string_quotes,
        string_spans,
        line_comment_ends,
        line_comment_starts,
        terminated: matches!(state, MaskState::Code | MaskState::LineComment),
    }
}

#[cfg(test)]
mod tests;
