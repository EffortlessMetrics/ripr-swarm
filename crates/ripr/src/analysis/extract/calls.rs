mod function_alias;
mod passed_by_name;
pub(in crate::analysis) mod path_value_map;

use function_alias::add_local_alias_calls;
pub(crate) use function_alias::local_fn_pointer_call;
use passed_by_name::{add_passed_by_name_calls, functions_run_by_method};
pub(crate) use passed_by_name::{is_passed_by_name, method_runs_argument};
use path_value_map::add_path_value_map_calls;

use super::mask_comments_and_strings;
use crate::analysis::facts::{CallFact, CallText};

/// Most distinct call names kept per source line. Every call fact carries
/// the full line text, so one line with N distinct callees holds N views of
/// the same line. The shared allocation keeps the in-memory cost linear, but
/// serialized facts inline the line per call, so the count is bounded.
/// Calls past the budget are dropped, which removes reach evidence (fewer
/// related-test links, never a stronger finding) rather than inventing any.
pub(crate) const MAX_CALL_FACTS_PER_LINE: usize = 256;

/// Whether `line` holds [`MAX_CALL_FACTS_PER_LINE`] facts, so the budget may
/// have dropped a call there. A proof that every call on the line is one
/// specific call must read such a line as unknown.
pub(crate) fn line_at_call_budget<'a>(
    calls: impl Iterator<Item = &'a CallFact>,
    line: usize,
) -> bool {
    calls.filter(|call| call.line == line).count() >= MAX_CALL_FACTS_PER_LINE
}

/// Whether any line of `calls` reached [`MAX_CALL_FACTS_PER_LINE`] facts, so
/// the budget may have dropped a call there. An absence proof ("no other call
/// to X") must read such a line as unknown.
pub(crate) fn has_saturated_line<'a>(calls: impl Iterator<Item = &'a CallFact>) -> bool {
    let mut per_line = std::collections::BTreeMap::<usize, usize>::new();
    for call in calls {
        let count = per_line.entry(call.line).or_insert(0);
        *count += 1;
        if *count >= MAX_CALL_FACTS_PER_LINE {
            return true;
        }
    }
    false
}

/// Byte ranges of `masked` inside a `stringify!` token tree, whose tokens are
/// never evaluated (#15278). `masked` has its comments and strings masked,
/// so a delimiter inside either does not end the range; an unclosed tree runs
/// to the end.
pub(crate) fn stringify_ranges(masked: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = masked.as_bytes();
    let mut ranges = Vec::new();
    for (start, _) in masked.match_indices("stringify") {
        if masked[..start].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let rest = &masked[start + "stringify".len()..];
        let Some(after_bang) = rest.trim_start().strip_prefix('!') else {
            continue;
        };
        let open_at = masked.len() - after_bang.trim_start().len();
        if !matches!(bytes.get(open_at), Some(b'(' | b'[' | b'{')) {
            continue;
        }
        let mut depth = 0usize;
        let mut end = masked.len();
        for (offset, byte) in bytes.iter().enumerate().skip(open_at) {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        ranges.push(open_at..end);
    }
    ranges
}

pub(crate) fn extract_call_facts(body: &str, start_line: usize) -> Vec<CallFact> {
    // Comments (line and block, nested) and string contents are erased
    // before scanning so commented-out calls never become evidence.
    // Masking preserves newlines and byte layout, so line attribution
    // stays exact; the fact text keeps the original source line.
    let masked = mask_comments_and_strings(body);
    let property_macros = super::property_macros::opaque_property_macros(&masked);
    // `#[derive(Error)]`, `#[cfg(test)]` and `#[should_panic(..)]` are
    // attributes, not calls: a parenthesis inside one names no function, so
    // it must not lend reach to a same-named function (#6924). Parameter
    // attributes whose arguments the test runs (`#[values(make(1))]`) stay
    // calls.
    let attributes: Vec<_> = attribute_ranges(&masked)
        .into_iter()
        .filter(|range| !runs_its_arguments(&masked[range.clone()]))
        .collect();
    // #20189: `stringify!(owner(120))` renders its argument as text, so
    // nothing in it runs. A call there would lend its literals to the owner.
    let quoted = stringify_ranges(&masked);
    let mut attribute_index = 0;
    let mut line_offset = 0;
    let mut property_index = 0;
    let mut line_property_start = 0;
    let mut line_property_end = 0;
    let mut calls = Vec::new();
    let mut passed = Vec::new();
    for (offset, (masked_line, original_line)) in masked
        .split_inclusive('\n')
        .zip(body.split_inclusive('\n'))
        .enumerate()
    {
        while property_macros
            .get(line_property_start)
            .is_some_and(|item| item.range.end <= line_offset)
        {
            line_property_start += 1;
        }
        line_property_end = line_property_end.max(line_property_start);
        while property_macros
            .get(line_property_end)
            .is_some_and(|item| item.range.start < line_offset + masked_line.len())
        {
            line_property_end += 1;
        }
        let line_properties = &property_macros[line_property_start..line_property_end];
        let scan_line = masked_line;
        // One shared allocation per line, built on the first call, instead
        // of one copy of the line per call (quadratic on a long line).
        let mut line_text: Option<CallText> = None;
        let mut line_names: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        let bytes = scan_line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            while property_macros
                .get(property_index)
                .is_some_and(|item| item.range.end <= line_offset + i)
            {
                property_index += 1;
            }
            while attributes
                .get(attribute_index)
                .is_some_and(|range| range.end <= line_offset + i)
            {
                attribute_index += 1;
            }
            if bytes[i] == b'('
                && !attributes
                    .get(attribute_index)
                    .is_some_and(|range| range.contains(&(line_offset + i)))
                && !property_macros
                    .get(property_index)
                    .is_some_and(|item| item.range.contains(&(line_offset + i)))
                && !quoted
                    .iter()
                    .any(|range| range.start < line_offset + i && line_offset + i < range.end)
                && let Some((start, end)) = call_name_bounds_before_paren(scan_line, i)
            {
                let name = &scan_line[start..end];
                passed.extend(
                    functions_run_by_method(scan_line, start, name, i)
                        .into_iter()
                        .map(|path| (start_line + offset, path)),
                );
                // Facts on one line differ only by name (the text is the
                // line), so a repeated name is the duplicate the final
                // dedup would drop; skip it before allocating anything.
                if is_call_name(name)
                    && line_names.len() < MAX_CALL_FACTS_PER_LINE
                    && line_names.insert(name)
                {
                    let text = line_text.get_or_insert_with(|| {
                        property_safe_call_text(original_line, line_offset, line_properties).into()
                    });
                    calls.push(CallFact {
                        line: start_line + offset,
                        name: name.to_string(),
                        text: text.clone(),
                    });
                }
            }
            i += 1;
        }
        line_offset += masked_line.len();
    }
    add_local_alias_calls(&masked, body, start_line, &mut calls);
    add_path_value_map_calls(&masked, body, start_line, &mut calls);
    // Last: the dedup below keeps the first fact of a name on a line, and any
    // fact above says more about the call than this one.
    add_passed_by_name_calls(&passed, body, &mut calls);
    calls.sort_by(|a, b| a.line.cmp(&b.line).then(a.name.cmp(&b.name)));
    calls.dedup_by(|a, b| a.line == b.line && a.name == b.name);
    calls
}

/// Whether the attribute's arguments are expressions a test runs: rstest's
/// `#[values(..)]`, `#[with(..)]`, `#[case(..)]` and `#[future(..)]`,
/// `#[test_case(..)]`, and test-strategy's `#[strategy(..)]`, which can sit
/// inside a test's parameter list.
pub(crate) fn runs_its_arguments(attribute: &str) -> bool {
    let inner = attribute.trim_start_matches('#').trim_start();
    let inner = inner.strip_prefix('[').unwrap_or(inner).trim_start();
    let path_end = inner
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == ':'))
        .unwrap_or(inner.len());
    let name = inner[..path_end].rsplit("::").next().unwrap_or_default();
    matches!(
        name,
        "values" | "with" | "case" | "future" | "test_case" | "strategy"
    )
}

/// Byte ranges of every outer or inner attribute (`#[..]`, `#![..]`) in
/// `masked`, which has comments and string contents erased, so a `#` or
/// bracket inside either cannot open or close one. Sorted by start; nested
/// attributes fall inside their parent's range.
pub(crate) fn attribute_ranges(masked: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = masked.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'#' {
            i += 1;
            continue;
        }
        let mut open = i + 1;
        while open < bytes.len() && bytes[open].is_ascii_whitespace() {
            open += 1;
        }
        if bytes.get(open) == Some(&b'!') {
            open += 1;
            while open < bytes.len() && bytes[open].is_ascii_whitespace() {
                open += 1;
            }
        }
        if bytes.get(open) != Some(&b'[') {
            i += 1;
            continue;
        }
        let mut depth = 0usize;
        let mut end = None;
        for (offset, byte) in bytes[open..].iter().enumerate() {
            match byte {
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + offset + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        // An unclosed attribute is malformed source; claim nothing for it.
        let Some(end) = end else {
            break;
        };
        ranges.push(i..end);
        i = end;
    }
    ranges
}

fn is_call_name_char(ch: char) -> bool {
    if ch.is_ascii() {
        crate::analysis::is_name_letter(ch) || ch == '_'
    } else {
        !ch.is_whitespace() && !matches!(ch, '\u{200e}' | '\u{200f}')
    }
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || !byte.is_ascii() || byte == b'_'
}

fn skip_ascii_whitespace(source: &str, start: usize) -> usize {
    let bytes = source.as_bytes();
    let mut cursor = start;
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    cursor
}

/// Whether `{`/`(`/[` opens a `macro_rules! name …` body rather than a normal
/// item block. `marker_start` is where the last `macro_rules!` lying wholly
/// inside `before_delimiter` begins (what `rfind` would return), if any.
fn macro_rules_definition_opens_delimiter(
    before_delimiter: &str,
    marker_start: Option<usize>,
) -> bool {
    let Some(marker_start) = marker_start else {
        return false;
    };
    let mut cursor =
        skip_ascii_whitespace(before_delimiter, marker_start + MACRO_RULES_MARKER.len());
    let bytes = before_delimiter.as_bytes();
    let Some(&first) = bytes.get(cursor) else {
        return false;
    };
    if !((first.is_ascii_alphabetic() || !first.is_ascii()) || first == b'_') {
        return false;
    }
    cursor += 1;
    while bytes.get(cursor).is_some_and(|byte| is_name_byte(*byte)) {
        cursor += 1;
    }
    skip_ascii_whitespace(before_delimiter, cursor) == before_delimiter.len()
}

const MACRO_RULES_MARKER: &str = "macro_rules!";

/// Whether `offset` sits inside macro token trees: invocation delimiters
/// (`name!(..)`, `name![..]`, `name!{..}`) or a `macro_rules!` definition body.
#[cfg(test)]
fn offset_inside_macro_invocation_delimiters(masked: &str, offset: usize) -> bool {
    offsets_inside_macro_invocation_delimiters(masked, &[offset])
        .first()
        .copied()
        .unwrap_or(false)
}

/// [`offset_inside_macro_invocation_delimiters`] for every offset in
/// `offsets`, answered in one forward pass over `masked` (offsets in any
/// order; answers align with `offsets`). Asking per offset rescanned the whole
/// prefix and searched it backwards for `macro_rules!` at every delimiter,
/// which made a file with many attributes cubic in its length (bevy pilot
/// spent most of its evidence stage here).
pub(crate) fn offsets_inside_macro_invocation_delimiters(
    masked: &str,
    offsets: &[usize],
) -> Vec<bool> {
    let bytes = masked.as_bytes();
    let mut order: Vec<usize> = (0..offsets.len()).collect();
    order.sort_by_key(|&position| offsets[position]);
    let mut answers = vec![false; offsets.len()];
    let markers: Vec<usize> = masked
        .match_indices(MACRO_RULES_MARKER)
        .map(|(start, _)| start)
        .collect();
    let mut stack: Vec<bool> = Vec::new();
    let mut macro_depth = 0usize;
    let mut index = 0usize;
    for position in order {
        let offset = offsets[position].min(bytes.len());
        while index < offset {
            match bytes[index] {
                b'(' | b'[' | b'{' => {
                    let before = masked[..index].trim_end();
                    let invocation = before.as_bytes().last() == Some(&b'!');
                    let is_macro = invocation || {
                        let fitting = markers.partition_point(|&start| {
                            start + MACRO_RULES_MARKER.len() <= before.len()
                        });
                        let marker = fitting.checked_sub(1).map(|last| markers[last]);
                        macro_rules_definition_opens_delimiter(before, marker)
                    };
                    macro_depth += usize::from(is_macro);
                    stack.push(is_macro);
                }
                b')' | b']' | b'}' => {
                    macro_depth -= usize::from(stack.pop() == Some(true));
                }
                _ => {}
            }
            index += 1;
        }
        answers[position] = macro_depth > 0;
    }
    answers
}

/// CallFact already owns a source line. Exclude opaque arguments from that
/// same line so later argument readers cannot select a discarded earlier call.
/// This is a deny-only analysis view, never original-byte/source-commitment
/// authority. FunctionFact.body and FileFacts.source retain their exact bytes.
fn property_safe_call_text(
    line: &str,
    offset: usize,
    macros: &[super::property_macros::OpaquePropertyMacro<'_>],
) -> String {
    if macros.is_empty() {
        return line.trim().to_string();
    }
    let mut cursor = 0;
    let mut text = String::with_capacity(line.len());
    for item in macros {
        if item.range.end <= offset {
            continue;
        }
        if item.range.start >= offset + line.len() {
            break;
        }
        let start = item.range.start.saturating_sub(offset);
        let end = (item.range.end - offset).min(line.len());
        text.push_str(&line[cursor..start]);
        text.extend(std::iter::repeat_n(' ', end - start));
        cursor = end;
    }
    text.push_str(&line[cursor..]);
    // Match the original line's trimming, preserving all newly blanked byte
    // positions rather than trimming away an opaque prefix after masking.
    let leading = line.len() - line.trim_start().len();
    let end = line.trim_end().len();
    text.truncate(end);
    text.drain(..leading.min(end));
    text
}

pub(crate) fn call_name_bounds_before_paren(
    line: &str,
    paren_index: usize,
) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut end = paren_index;
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    if bytes[end - 1] == b'>' {
        end = turbofish_start(line, end)?;
    }
    // Rust identifiers may be non-ASCII (`fn prëis`, `fn 日本`, or a
    // decomposed `pre\u{308}is`), so the scan walks back by character:
    // stopping at the first non-ASCII byte would name the call `is` for
    // `prëis(`. A non-ASCII character joins the name unless it is whitespace
    // Rust accepts (U+0085, U+200E/F, U+2028/9), so `return\u{85}price(` still
    // reads `price`. Other non-ASCII punctuation (`x→foo(`) glues on; that name
    // matches no owner, so the reading fails toward a missed call, never
    // toward a shorter name that could be another owner's.
    let start = line[..end]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_call_name_char(*ch))
        .last()
        .map_or(end, |(at, _)| at);
    (start < end).then_some((start, end))
}

/// The byte length of a turbofish (`::<u8, Vec<T>>`) opening `text`, or 0
/// when `text` does not open with one, its brackets do not close, or it holds
/// a parenthesis, brace or `;` (fn-pointer or `Fn()` arguments, const
/// blocks, array lengths), which this reading refuses.
pub(crate) fn turbofish_len(text: &str) -> usize {
    let Some(rest) = text.strip_prefix("::<") else {
        return 0;
    };
    let bytes = rest.as_bytes();
    let mut depth = 1usize;
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return "::<".len() + at + 1;
                }
            }
            b'(' | b')' | b';' | b'{' | b'}' => return 0,
            _ => {}
        }
    }
    0
}

fn turbofish_start(line: &str, end: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut depth = 0usize;
    let mut i = end;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b'>' => depth += 1,
            b'<' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return line[..i].strip_suffix("::").map(str::len);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_call_name(name: &str) -> bool {
    !matches!(
        name,
        "if" | "while"
            | "match"
            | "for"
            | "loop"
            | "assert"
            | "assert_eq"
            | "assert_ne"
            | "assert_matches"
    )
}

#[cfg(test)]
fn call_names(calls: &[CallFact]) -> Vec<&str> {
    calls.iter().map(|call| call.name.as_str()).collect()
}

#[cfg(test)]
mod tests;
