//! Deny-only lexical boundaries for unresolved property macros.
//!
//! Existing Rust literal/comment boundaries are borrowed. These ranges establish no macro
//! identity or execution semantics; they only prevent opaque tokens from
//! becoming executable calls/functions on parser and fallback paths.

use std::ops::Range;

pub(crate) struct OpaquePropertyMacro<'a> {
    pub(crate) name: &'a str,
    pub(crate) range: Range<usize>,
    pub(crate) body_start: usize,
}

pub(crate) fn may_have_property_macro(text: &str) -> bool {
    text.contains("prop_assert") || text.contains("proptest") || text.contains("quickcheck")
}

/// Find recognized leaf spellings without copying or reparsing source.
/// Unclosed or mismatched delimiters quarantine the remaining suffix.
pub(crate) fn opaque_property_macros(source: &str) -> Vec<OpaquePropertyMacro<'_>> {
    if !may_have_property_macro(source) {
        return Vec::new();
    }
    let bytes = source.as_bytes();
    let mut result = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if let Some(end) = crate::analysis::syntax::non_code_token_end(source, cursor) {
            cursor = end;
            continue;
        }
        if !identifier_byte(bytes[cursor]) {
            cursor += 1;
            continue;
        }
        let start = cursor;
        while cursor < bytes.len() && identifier_byte(bytes[cursor]) {
            cursor += 1;
        }
        let name = &source[start..cursor];
        if !matches!(
            name,
            "proptest" | "quickcheck" | "prop_assert" | "prop_assert_eq" | "prop_assert_ne"
        ) {
            continue;
        }
        let bang = skip_trivia(source, cursor);
        if bytes.get(bang) != Some(&b'!') {
            continue;
        }
        let open = skip_trivia(source, bang + 1);
        let Some(&delimiter) = bytes.get(open) else {
            continue;
        };
        if !matches!(delimiter, b'(' | b'[' | b'{') {
            continue;
        }
        // Match delimiters iteratively. A malformed or over-budget tree
        // remains opaque through EOF; it never exposes a later fake test.
        let mut stack = Vec::new();
        let mut end = bytes.len();
        let mut offset = open;
        while offset < bytes.len() {
            if let Some(after) = crate::analysis::syntax::non_code_token_end(source, offset) {
                offset = after;
                continue;
            }
            match bytes[offset] {
                b'(' => stack.push(b')'),
                b'[' => stack.push(b']'),
                b'{' => stack.push(b'}'),
                b')' | b']' | b'}' => {
                    if stack.pop() != Some(bytes[offset]) {
                        break;
                    }
                    if stack.is_empty() {
                        end = offset + 1;
                        break;
                    }
                }
                _ => {}
            }
            if stack.len() > 256 {
                break;
            }
            offset += 1;
        }
        result.push(OpaquePropertyMacro {
            name,
            range: start..end,
            body_start: open + 1,
        });
        cursor = end;
    }
    result
}

/// Borrow the source segments outside opaque token trees, preserving offsets.
pub(crate) fn outside_property_macros<'a>(
    text: &'a str,
    macros: &'a [OpaquePropertyMacro<'_>],
) -> impl Iterator<Item = (usize, &'a str)> {
    let mut start = 0;
    macros
        .iter()
        .map(move |item| item.range.clone())
        .chain(std::iter::once(text.len()..text.len()))
        .map(move |range| {
            let part = (start, &text[start..range.start]);
            start = range.end;
            part
        })
}

/// Preserve byte and line coordinates for existing raw-body scanners while
/// refusing every token inside an opaque property invocation. The original
/// function/file bytes remain the source and ownership authority.
pub(crate) fn property_safe_scanner_text(text: &str) -> std::borrow::Cow<'_, str> {
    mask_evidence_ranges(
        text,
        opaque_property_macros(text)
            .into_iter()
            .map(|item| item.range),
    )
}

/// A deny-only view for sorted, disjoint ranges supplied by a syntax owner.
/// This preserves original byte/line coordinates; it grants no evidence.
pub(crate) fn mask_evidence_ranges(
    text: &str,
    ranges: impl IntoIterator<Item = Range<usize>>,
) -> std::borrow::Cow<'_, str> {
    let mut ranges = ranges.into_iter().peekable();
    if ranges.peek().is_none() {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut safe = String::with_capacity(text.len());
    let mut start = 0;
    for range in ranges {
        safe.push_str(&text[start..range.start]);
        safe.extend(text[range.clone()].bytes().map(|byte| {
            if byte == b'\n' {
                '\n'
            } else if byte == b'\r' {
                '\r'
            } else {
                ' '
            }
        }));
        start = range.end;
    }
    safe.push_str(&text[start..]);
    std::borrow::Cow::Owned(safe)
}

/// Identifier mentions are diagnostic only. Literal/comment text is excluded.
pub(crate) fn mentioned_identifiers(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut identifiers = std::collections::BTreeSet::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if let Some(end) = crate::analysis::syntax::non_code_token_end(text, cursor) {
            cursor = end;
            continue;
        }
        if !identifier_byte(bytes[cursor]) {
            cursor += 1;
            continue;
        }
        let start = cursor;
        while cursor < bytes.len() && identifier_byte(bytes[cursor]) {
            cursor += 1;
        }
        identifiers.insert(text[start..cursor].to_string());
    }
    identifiers.into_iter().collect()
}

/// Call-shaped identifiers outside comments/literals. This is deny-only input:
/// its names cannot create a call fact, relation, or assertion oracle.
pub(crate) fn lexical_call_names(text: &str) -> std::collections::BTreeSet<String> {
    let bytes = text.as_bytes();
    let mut names = std::collections::BTreeSet::new();
    let mut cursor = 0;
    let mut previous_word = "";
    let mut brace_depth = 0usize;
    let mut enum_depth = None;
    let mut pending_enum = false;
    while cursor < bytes.len() {
        if let Some(end) = crate::analysis::syntax::non_code_token_end(text, cursor) {
            cursor = end;
            continue;
        }
        if !identifier_byte(bytes[cursor]) {
            if matches!(bytes[cursor], b';' | b'=' | b'{' | b'}') {
                previous_word = "";
            }
            match bytes[cursor] {
                b'{' => {
                    brace_depth += 1;
                    if pending_enum {
                        enum_depth = Some(brace_depth);
                        pending_enum = false;
                    }
                }
                b'}' => {
                    if enum_depth == Some(brace_depth) {
                        enum_depth = None;
                    }
                    brace_depth = brace_depth.saturating_sub(1);
                }
                _ => {}
            }
            cursor += 1;
            continue;
        }
        let mut start = cursor;
        while cursor < bytes.len() && identifier_byte(bytes[cursor]) {
            cursor += 1;
        }
        if &text[start..cursor] == "r" && bytes.get(cursor) == Some(&b'#') {
            cursor += 1;
            start = cursor;
            while cursor < bytes.len() && identifier_byte(bytes[cursor]) {
                cursor += 1;
            }
        }
        let name = &text[start..cursor];
        // Declaration names and tuple-pattern binders are not independent
        // execution. This changes refusal-set subtraction only, never the
        // general call producer or ordinary function admission.
        let declaration_name = matches!(
            previous_word,
            "fn" | "struct" | "enum" | "type" | "trait" | "let"
        );
        let declaration_keyword =
            matches!(name, "fn" | "struct" | "enum" | "type" | "trait" | "pub");
        if !declaration_name
            && !declaration_keyword
            && enum_depth.is_none()
            && call_follows_identifier(text, start, cursor)
        {
            names.insert(name.to_string());
        }
        if name == "enum" && enum_depth.is_none() {
            pending_enum = true;
        }
        previous_word = name;
    }
    names
}

fn call_follows_identifier(text: &str, start: usize, end: usize) -> bool {
    let tail = text[end..].trim_start();
    if tail.starts_with('(') {
        return true;
    }
    if !tail.starts_with("::<") {
        return false;
    }
    let Some(arguments) = text[end..].find('>').map(|offset| end + offset + 1) else {
        return false;
    };
    // Reuse the call producer's generic-argument boundary. This lexical
    // subtraction grants no call fact or namespace authority of its own.
    // Function types can contain parentheses within the generic arguments.
    // Accept only the parenthesis bound to this exact identifier by the
    // existing call producer; later unrelated calls cannot defeat refusal.
    text[arguments..].match_indices('(').any(|(offset, _)| {
        super::calls::call_name_bounds_before_paren(text, arguments + offset) == Some((start, end))
    })
}

/// Per-test refusal set. A genuine outside-span occurrence defeats refusal.
pub(crate) fn property_only_call_names(text: &str) -> std::collections::BTreeSet<String> {
    let macros = opaque_property_macros(text);
    if macros.is_empty() {
        return std::collections::BTreeSet::new();
    }
    let mut inside = std::collections::BTreeSet::new();
    for item in &macros {
        inside.extend(lexical_call_names(&text[item.range.clone()]));
    }
    for (_, outside) in outside_property_macros(text, &macros) {
        for name in lexical_call_names(outside) {
            inside.remove(&name);
        }
    }
    inside
}

fn identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

fn skip_trivia(text: &str, mut cursor: usize) -> usize {
    let bytes = text.as_bytes();
    loop {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let tail = &text[cursor..];
        if !(tail.starts_with("//") || tail.starts_with("/*")) {
            return cursor;
        }
        if let Some(end) = crate::analysis::syntax::non_code_token_end(text, cursor) {
            cursor = end;
        } else {
            return cursor;
        }
    }
}

#[cfg(test)]
mod tests;
