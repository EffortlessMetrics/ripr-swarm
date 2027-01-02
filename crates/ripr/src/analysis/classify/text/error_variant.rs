use super::{delimited_contents_at, enum_variant_values};
use crate::analysis::extract::mask_with_string_delimiter_quotes;

pub(in crate::analysis) fn exact_error_variant(text: &str) -> Option<String> {
    let open = match find_err_segment(text, "Err(") {
        Some(start) => start + "Err".len(),
        // `Err::<T, E>(..)` constructs the same error: without this the
        // turbofish spelling escaped the RIPR-SPEC-0106 sibling-variant
        // binding, so any exact error pin could confirm it.
        None => turbofish_err_open(text)?,
    };
    let inner = delimited_contents_at(text, open)?;
    let inner = unboxed_error_expression(inner.trim());
    let outer_expression = inner
        .char_indices()
        .find(|(_, ch)| matches!(ch, '(' | '{' | '['))
        .map_or(inner, |(index, _)| &inner[..index])
        .trim();
    let values = enum_variant_values(outer_expression);
    (values.len() == 1).then(|| values[0].clone())
}

/// The expression a `Box::new(..)` wrapper boxes, or `expression` itself.
///
/// `Err(Box::new(E::V))` is how a `Box<dyn Error>` owner returns `E::V`:
/// boxing erases the static type, not the variant, and a test pins it by
/// downcasting back to `E` (RIPR-SPEC-0175). Only a wrapper that spans the
/// whole expression unwraps (`Box::new(a).into()` stays opaque), and only
/// `Box::new`: `.into()` and `From` conversions may map the variant to
/// another type's, so they keep their wrapper-seam reading.
pub(in crate::analysis) fn unboxed_error_expression(expression: &str) -> &str {
    let expression = expression.trim();
    for prefix in [
        "Box::new(",
        "std::boxed::Box::new(",
        "alloc::boxed::Box::new(",
    ] {
        if let Some(rest) = expression.strip_prefix(prefix)
            && let Some(boxed) = rest.strip_suffix(')')
            && delimited_contents_at(expression, prefix.len() - 1)
                .is_some_and(|contents| contents.trim() == boxed.trim())
        {
            return unboxed_error_expression(boxed);
        }
    }
    expression
}

/// The exact error variant a changed line produces: an
/// `Err(Type::Variant)` construction ([`exact_error_variant`]) or a
/// statement-level `.ok_or(Type::Variant)?` / `.ok_or_else(|| ..)?`
/// conversion ([`question_mark_error_variant`], #6695).
///
/// The single identity owner for the RIPR-SPEC-0106 sibling-variant gate:
/// the diff-mode reveal gate, the repo-mode seam discriminator, and the
/// repo-mode oracle comparison all read it, so an `ok_or` line cannot be
/// variant-gated on one path and opaque on the other. Whether the `?`
/// returns from the owner (rather than a closure) is a body-level question
/// this line-level reader does not answer; flow owns it.
///
/// When both readers find a variant and they differ (a nested
/// `x.map(|_| Err(E::V)).ok_or(E::W)?`), the line names two errors and the
/// identity is opaque: `None` (fail-closed, PR #6786 review).
///
/// A line that spells `.ok_or` beside an `Err(..)` construction names its
/// error through two routes; unless every qualified variant on it is the
/// constructed one (`Err(E::V).or_else(|_| x.ok_or(E::W))?` is not), the
/// identity is opaque too.
pub(in crate::analysis) fn changed_error_variant(text: &str) -> Option<String> {
    match (exact_error_variant(text), question_mark_error_variant(text)) {
        (Some(constructed), Some(returned)) => (constructed == returned).then_some(constructed),
        (Some(constructed), None) if text.contains(".ok_or") => enum_variant_values(text)
            .iter()
            .all(|value| *value == constructed)
            .then_some(constructed),
        (constructed, returned) => constructed.or(returned),
    }
}

/// #21893: [`standalone_error_variant_construction`] identity for callers that
/// already know the text is not a multi-line `Err(..)` payload line (#18602,
/// #18664). [`changed_error_variant`] omits it so payload-only diff probes
/// keep the enclosing `Err` construction reader.
pub(in crate::analysis) fn changed_error_variant_ok_or_fragment(text: &str) -> Option<String> {
    changed_error_variant(text).or_else(|| standalone_error_variant_construction(text))
}

/// Whether `text` is (or sits inside) a statement that supplies an error
/// through `.ok_or` / `.ok_or_else` (#21893). Standalone variant fragments are
/// error-path identities only in that context, not on ordinary enum returns.
pub(in crate::analysis) fn text_in_ok_or_statement_context(text: &str) -> bool {
    text.contains(".ok_or_else(") || text.contains(".ok_or(")
}

/// A changed fragment that is only a qualified enum variant with a tuple or
/// struct payload, as written inside `.ok_or(Type::Variant(..))?`
/// (`ParseError::Syntax(i)`). Diff probes often carry just that argument,
/// not the enclosing `ok_or` call (#21893, #7063). Unit variants (`Level::Debug`)
/// are out of scope: they are not error-payload owners and must not inherit the
/// error-variant identity reader (RIPR-SPEC-0197 / #22519).
pub(in crate::analysis) fn standalone_error_variant_construction(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches(';').trim_end_matches(',');
    if text.is_empty() || text.contains(".ok_or") || spells_result_err(text) {
        return None;
    }
    let head: String = text
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == ':')
        .collect();
    if head.is_empty() {
        return None;
    }
    let payload = text[head.len()..].trim();
    if payload.is_empty()
        || !(payload.starts_with('(') || payload.starts_with('{'))
        || !balanced_variant_payload_spans_remainder(payload)
    {
        return None;
    }
    let values = enum_variant_values(&head);
    if values.len() != 1 || values[0] != head {
        return None;
    }
    head.rsplit("::")
        .next()
        .and_then(|variant| variant.chars().next())
        .is_some_and(|ch| ch.is_ascii_uppercase())
        .then_some(head)
}

/// #7063 / #21893: whether an assertion names `variant_path` only through a
/// payload pattern that cannot observe a payload-only change (`_`, `..`,
/// `{ .. }`, `{ field: _ }`, `(..)`).
pub(in crate::analysis) fn assertion_ignores_error_variant_payload(
    assertion_text: &str,
    variant_path: &str,
) -> bool {
    let Some(variant) = variant_path.rsplit("::").next().filter(|v| !v.is_empty()) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(assertion_text);
    let mut found = false;
    for (start, _) in masked.match_indices(variant) {
        let end = start + variant.len();
        let before_ok = !masked[..start]
            .chars()
            .next_back()
            .is_some_and(continues_identifier);
        let after_ok = !masked[end..]
            .chars()
            .next()
            .is_some_and(continues_identifier);
        if !before_ok || !after_ok {
            continue;
        }
        found = true;
        // Read payload from the original text: masking preserves byte length
        // but clears string contents, which would look wildcard-only.
        let payload = assertion_text[end..].trim_start();
        let ignores = payload_after_variant(payload)
            .is_some_and(|payload| payload_is_wildcard_only(&payload));
        if !ignores {
            return false;
        }
    }
    found
}

/// Whether `payload` is a single `(...)` or `{...}` group with nothing after it.
fn balanced_variant_payload_spans_remainder(payload: &str) -> bool {
    let payload = payload.trim();
    if payload.is_empty() {
        return true;
    }
    leading_group_contents(payload).is_some_and(|inner| inner.len() + 2 == payload.len())
}

/// The contents of the `(..)` or `{..}` group `text` starts with, or `None`
/// when it starts with neither or the group does not close. Unlike
/// [`delimited_contents_at`], which reads parentheses only, a struct payload
/// (`Syntax { pos: i }`) is a group too. Brackets inside strings and comments
/// do not count.
fn leading_group_contents(text: &str) -> Option<&str> {
    if !text.starts_with(['(', '{']) {
        return None;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let mut depth = 0usize;
    for (index, ch) in masked.char_indices() {
        match ch {
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return text.get(1..index);
                }
            }
            _ => {}
        }
    }
    None
}

fn payload_after_variant(rest: &str) -> Option<String> {
    let rest = rest.trim_start();
    let open = rest.chars().next()?;
    let close = match open {
        '(' => ')',
        '{' => '}',
        _ => return None,
    };
    let inner = leading_group_contents(rest)?;
    Some(format!("{open}{inner}{close}"))
}

fn payload_is_wildcard_only(payload: &str) -> bool {
    let payload: String = payload.chars().filter(|ch| !ch.is_whitespace()).collect();
    if payload.is_empty() {
        return false;
    }
    match payload.as_bytes()[0] {
        b'(' => {
            let inner = payload
                .strip_prefix('(')
                .and_then(|rest| rest.strip_suffix(')'))
                .unwrap_or_default();
            inner.is_empty()
                || inner == ".."
                || inner == "_"
                || inner.split(',').all(|part| {
                    let part = part.trim();
                    part.is_empty() || part == "_" || part == ".."
                })
        }
        b'{' => {
            let inner = payload
                .strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
                .unwrap_or_default();
            inner == ".."
                || inner.split(',').all(|field| {
                    let field = field.trim();
                    field.is_empty()
                        || field == ".."
                        || field.split_once(':').is_some_and(|(_, value)| {
                            let value = value.trim();
                            value == "_" || value == ".."
                        })
                })
        }
        _ => false,
    }
}

/// Byte offset of the first `pattern` (`Err(` or `Err::<`) whose `Err` is a
/// whole path segment of code: `MyErr::<E>(E::V)` constructs a custom type,
/// not a `Result::Err`, so a substring hit must not bind the error identity
/// (#7094 review). Any non-ASCII character before `Err` continues an
/// identifier (a combining mark in `My\u{301}Err`), and a spelling inside a
/// string literal or comment (`return Ok(0); // was Err(E::X)`) is not a
/// construction. The mask keeps byte offsets, so callers read the original
/// text at the returned offset.
/// `Result::Err(..)` and `std::result::Result::Err(..)` still match.
///
/// A fragment that opens or closes a string begun on another line (an odd
/// count of string-delimiter `"` — counted by the same scan the mask runs,
/// so a quote inside a comment, a character literal or an escape is never
/// one, #7130 review) would invert the mask, so it is searched as written.
fn find_err_segment(text: &str, pattern: &str) -> Option<usize> {
    let (masked, delimiter_quotes) = mask_with_string_delimiter_quotes(text);
    let code = if delimiter_quotes % 2 == 1 {
        text.to_string()
    } else {
        masked
    };
    code.match_indices(pattern)
        .map(|(start, _)| start)
        .find(|start| {
            !code[..*start]
                .chars()
                .next_back()
                .is_some_and(continues_identifier)
        })
}

/// Whether `ch` can end an identifier that `Err` would continue. Non-ASCII
/// characters other than whitespace (`U+2028`, `U+0085`) and the
/// direction marks Rust also reads as whitespace can only be part of one.
fn continues_identifier(ch: char) -> bool {
    crate::analysis::is_name_letter(ch)
        || ch == '_'
        || (!ch.is_ascii() && !ch.is_whitespace() && !matches!(ch, '\u{200E}' | '\u{200F}'))
}

/// Whether `text` spells a `Result::Err` construction, `Err(..)` or
/// `Err::<..>(..)`, with `Err` as a whole path segment.
pub(in crate::analysis) fn spells_result_err(text: &str) -> bool {
    find_err_segment(text, "Err(").is_some() || turbofish_err_open(text).is_some()
}

/// Byte offset of the `(` that opens the argument of the first
/// `Err::<..>(` turbofish constructor, or `None`.
fn turbofish_err_open(text: &str) -> Option<usize> {
    let start = find_err_segment(text, "Err::<")?;
    let generics = start + "Err::".len();
    let mut depth = 0i32;
    for (offset, ch) in text[generics..].char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    let after = generics + offset + 1;
                    return text[after..].starts_with('(').then_some(after);
                }
            }
            _ => {}
        }
    }
    None
}

/// #21698: `text` without the spellings that name a type or value but compare
/// nothing: the type arguments of a std constructor or container
/// (`Ok::<u64, Error>(3)`, `Result::<u64, Error>::Ok(3)`,
/// `collect::<Result<_, Error>>()`, `size_of::<Error>()`) and the tuple or
/// array elements an immediate projection discards (`(3, Error::Empty).0`).
/// `None` when nothing changes.
///
/// The RIPR-SPEC-0106 matching reads the enum and variant from an assertion's
/// spelling, so each of these read as a comparison against the changed error.
/// Type arguments of an `Err(..)` or `Some(..)` construction stay: there the
/// compared value is, or may hold, the error itself (`Err::<_, Error>(want)`).
/// Type arguments of other names stay too (`"x".parse::<Error>()` picks the
/// compared value's type), as do const arguments in braces.
pub(in crate::analysis) fn compared_value_text(text: &str) -> Option<String> {
    // One mask for the whole rewrite: every removed or replaced range is
    // balanced code, so editing the mask alongside the text keeps it the mask
    // of the text. Each scan resumes where the last rewrite happened instead
    // of at the start, which kept a long assertion's cost quadratic (#23363).
    let mut current = text.to_string();
    let mut masked = crate::analysis::extract::mask_comments_and_strings(text);
    let mut from = 0;
    while let Some(found) = annotation_type_arguments(&current, &masked, from) {
        count_scanned(found.end.saturating_sub(from));
        current.replace_range(found.start..found.end, "");
        masked.replace_range(found.start..found.end, "");
        from = found.resume();
        if joins_tokens(&current, found.start, found.start) {
            masked = crate::analysis::extract::mask_comments_and_strings(&current);
            from = 0;
        }
    }
    count_scanned(masked.len().saturating_sub(from));
    let mut from = 0;
    while let Some(found) = discarding_projection(&current, &masked, from) {
        count_scanned(found.end.saturating_sub(from));
        let kept = crate::analysis::extract::mask_comments_and_strings(&found.replacement);
        masked.replace_range(found.start..found.end, &kept);
        current.replace_range(found.start..found.end, &found.replacement);
        from = found.resume();
        let end = found.start + found.replacement.len();
        if joins_tokens(&current, found.start, end) {
            masked = crate::analysis::extract::mask_comments_and_strings(&current);
            from = 0;
        } else if let Some(before) = candidate_ending_before(&masked, found.start) {
            from = from.min(before);
        }
    }
    count_scanned(masked.len().saturating_sub(from));
    (current != text).then_some(current)
}

/// One rewrite a scan found: replace `start..end` with `replacement`.
struct Rewrite {
    start: usize,
    end: usize,
    replacement: String,
    /// The earliest candidate before `start` that was read and refused for a
    /// reason this rewrite may change (its own text holds the rewritten
    /// range). Every other refusal depends only on text the rewrite leaves
    /// alone, so the next scan need not read it again.
    retry: Option<usize>,
}

impl Rewrite {
    /// Where the next scan starts so that it finds what a scan from the start
    /// of the rewritten text would find.
    fn resume(&self) -> usize {
        self.retry.map_or(self.start, |retry| retry.min(self.start))
    }
}

/// Whether the text spliced in at `start..end` touches a neighbour in a way
/// that can change what is a comment or a string: `/` meeting `*` or `/`, a
/// quote meeting a name or a quote, or a name or `#` meeting a quote, a `#`
/// or a string prefix (`None` + `r"a"` is no raw string). The edited mask is
/// then not the mask of the edited text, and the caller masks again. Two
/// plain names that meet (`None` + `as`) change no mask.
fn joins_tokens(text: &str, start: usize, end: usize) -> bool {
    let joins = |at: usize| {
        let (Some(left), Some(right)) = (text[..at].chars().next_back(), text[at..].chars().next())
        else {
            return false;
        };
        let quote = |ch: char| matches!(ch, '"' | '\'' | '#');
        let prefixes_a_string = || {
            text[at..]
                .trim_start_matches(continues_identifier)
                .starts_with(quote)
        };
        match left {
            '/' => matches!(right, '/' | '*'),
            '"' | '\'' => continues_identifier(right) || quote(right),
            left if left == '#' || continues_identifier(left) => {
                quote(right) || (continues_identifier(right) && prefixes_a_string())
            }
            _ => false,
        }
    };
    joins(start) || (end != start && joins(end))
}

/// The start of the bracketed literal that ends right before `at` (a `.` may
/// sit between). A rewrite at `at` can turn what follows that literal into the
/// index or field it was refused for lacking: `[a, b]([0], c).0` becomes
/// `[a, b][0]`. `masked` is already rewritten.
fn candidate_ending_before(masked: &str, at: usize) -> Option<usize> {
    let before = masked[..at].trim_end();
    let before = before.strip_suffix('.').unwrap_or(before).trim_end();
    let mut depth = 0usize;
    let mut open = None;
    for (offset, ch) in before.char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    open = Some(offset);
                    break;
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    // Back over the struct path or `vec!` that the literal may start with.
    let head = before[..open?].trim_end_matches(|ch: char| {
        continues_identifier(ch) || matches!(ch, ':' | '!') || ch.is_whitespace()
    });
    Some(head.len())
}

#[cfg(test)]
thread_local! {
    /// Bytes the scans were asked to read on this thread (#23363 work-unit
    /// regression pin): from each scan's start to the rewrite it found, or to
    /// the end of the text when it found none.
    pub(super) static BYTES_SCANNED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

fn count_scanned(bytes: usize) {
    #[cfg(test)]
    BYTES_SCANNED.with(|count| count.set(count.get() + bytes));
    #[cfg(not(test))]
    let _ = bytes;
}

/// The byte range (`::<..>` or `<..>`) of the first type argument list that
/// only annotates, with the whitespace around it. A turbofish is always one.
/// A bare `<` may compare (`Kind::Vec < k`), so it counts only where it
/// touches a type name that no non-std path qualifies. Either way the list
/// must read as types.
fn annotation_type_arguments(text: &str, masked: &str, from: usize) -> Option<Rewrite> {
    let mut retry = None;
    let mut chars = masked[from..]
        .char_indices()
        .map(|(at, ch)| (from + at, ch))
        .peekable();
    while let Some((start, ch)) = chars.next() {
        if !continues_identifier(ch) {
            continue;
        }
        let mut end = start + ch.len_utf8();
        while let Some(&(at, next)) = chars.peek() {
            if !continues_identifier(next) {
                break;
            }
            end = at + next.len_utf8();
            chars.next();
        }
        // Whether the name is a type, whose `<..>` needs no `::`.
        let is_type = match &masked[start..end] {
            "Result" | "Option" | "Vec" | "VecDeque" | "Box" | "PhantomData" | "HashMap"
            | "HashSet" | "BTreeMap" | "BTreeSet" => true,
            "Ok" | "None" | "size_of" | "align_of" => false,
            _ => continue,
        };
        let after_name = masked[end..].trim_start();
        let (arguments, turbofish) = match after_name.strip_prefix("::") {
            Some(rest) => (rest.trim_start(), true),
            None => (after_name, false),
        };
        let touching_type =
            is_type && masked[end..].starts_with('<') && std_or_unqualified(&masked[..start]);
        if !(turbofish || touching_type) || !arguments.starts_with('<') {
            continue;
        }
        let Some(length) = type_argument_length(arguments) else {
            continue;
        };
        let list = masked.len() - arguments.len();
        if !reads_as_type_arguments(&text[list..list + length]) {
            // A list nested in this one may be removed later.
            retry = retry.or(Some(start));
            continue;
        }
        let after = arguments[length..].trim_start();
        // `Result::<T, E>::Err(x)` and `Option::<T>::Some(x)` construct the
        // compared error itself.
        let constructs_error = after.strip_prefix("::").is_some_and(|member| {
            let member = member.trim_start();
            ["Err", "Some"].iter().any(|name| {
                member
                    .strip_prefix(name)
                    .is_some_and(|rest| !rest.starts_with(continues_identifier))
            })
        });
        if !constructs_error {
            return Some(Rewrite {
                start: end,
                end: masked.len() - after.len(),
                replacement: String::new(),
                // The name is read again: what follows it has changed.
                retry: retry.or(Some(start)),
            });
        }
    }
    None
}

/// Whether the path before a name, if any, starts at a standard library
/// root: `std::result::Result<..>` names the std type, `Kind::Vec` a variant.
fn std_or_unqualified(before: &str) -> bool {
    let mut rest = before.trim_end();
    let mut root = None;
    while let Some(head) = rest.strip_suffix("::") {
        let head = head.trim_end();
        let parent = head.trim_end_matches(continues_identifier);
        root = Some(&head[parent.len()..]);
        rest = parent.trim_end();
    }
    // An empty root is a leading `::`, or a `<..>::` qualifier.
    matches!(root, None | Some("std" | "core" | "alloc"))
}

/// Whether `arguments` (`<..>`) parses as a list of types, with no macro and
/// no call. `Fn(..)` sugar is the one parenthesis after a name in a type.
fn reads_as_type_arguments(arguments: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(arguments);
    let calls = masked.match_indices('(').any(|(open, _)| {
        let before = masked[..open].trim_end();
        let name = &before[before.trim_end_matches(continues_identifier).len()..];
        !matches!(name, "" | "Fn" | "FnMut" | "FnOnce" | "fn" | "dyn" | "impl")
    });
    !calls
        && !masked.contains('!')
        && crate::analysis::syntax::parse_clean_source_file(&format!("type T = P{arguments};"))
            .is_some()
}

/// The byte length of the balanced `<..>` that `text` opens with, or `None`
/// when it does not close or holds a braced const argument (a value).
fn type_argument_length(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut previous = ' ';
    for (at, ch) in text.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' if previous != '-' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            '{' => return None,
            _ => {}
        }
        previous = ch;
    }
    None
}

/// The first literal projection in `text`: the byte range it spans and the
/// text that stands for its value. `(a, b).N` and `[a, b][N]` keep one
/// element, through any parentheses around the literal (`((a, b,)).0`) and
/// an integer suffix on the index (`[a, b][1usize]`). `S { f: a, g: b }.f`
/// keeps the named field (#23363). `[a, b].len()` and `.is_empty()` read no
/// element at all, so the count stands for the literal.
fn discarding_projection(text: &str, masked: &str, from: usize) -> Option<Rewrite> {
    // A candidate that has its projection but could not be read (its literal
    // does not parse as one, or its index is not a number yet) may read once
    // a projection inside it is rewritten: `[a, b][[c].len()]`.
    let mut retry: Option<usize> = None;
    let rewrite = |start, end, replacement, retry| {
        Some(Rewrite {
            start,
            end,
            replacement,
            retry,
        })
    };
    for (open, ch) in masked[from..]
        .char_indices()
        .map(|(at, ch)| (from + at, ch))
    {
        if ch == '{' {
            match record_field_projection(text, masked, open) {
                RecordField::Kept(start, end, value) => return rewrite(start, end, value, retry),
                RecordField::Unread(start) => retry = retry.or(Some(start)),
                RecordField::None => {}
            }
            continue;
        }
        if !matches!(ch, '(' | '[') {
            continue;
        }
        // After a name or a closing bracket this is a call or an index, not a
        // tuple or array literal. `vec![..]` is the one macro read.
        let before = masked[..open].trim_end();
        let macro_array = ch == '['
            && before
                .strip_suffix("vec!")
                .is_some_and(|head| !head.ends_with(continues_identifier));
        if !macro_array && continues_an_expression(before) {
            continue;
        }
        let Some(close) = closing_bracket(masked, open) else {
            continue;
        };
        let rest = &masked[close + 1..];
        let trimmed = rest.trim_start();
        let start = if macro_array {
            before.len() - "vec!".len()
        } else {
            open
        };
        if ch == '[' {
            match literal_length(text, masked, open, close) {
                Some(Some((count, used))) => return rewrite(start, used, count, retry),
                Some(None) => retry = retry.or(Some(start)),
                None => {}
            }
        }
        let (index, used) = if ch == '(' {
            let Some(field) = trimmed.strip_prefix('.') else {
                continue;
            };
            let field = field.trim_start();
            let digits = field.len() - field.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            (&field[..digits], masked.len() - field.len() + digits)
        } else {
            let Some(inner) = trimmed.strip_prefix('[') else {
                continue;
            };
            let Some(stop) = inner.find(']') else {
                continue;
            };
            (
                unsuffixed_index(inner[..stop].trim()),
                masked.len() - inner.len() + stop + 1,
            )
        };
        let element = index
            .parse::<usize>()
            .ok()
            .and_then(|index| literal_element(&text[open..=close], index));
        match element {
            Some(element) => return rewrite(start, used, element, retry),
            // A tuple field must be digits to be a projection at all; an
            // array index may still become a number.
            None if ch == '[' || !index.is_empty() => retry = retry.or(Some(start)),
            None => {}
        }
    }
    None
}

/// Whether an opening bracket right after `before` continues the expression
/// that `before` ends with: a call, an index, a macro (`name!`) or a generic
/// path, not a literal of its own. A `!` that negates (`![a].is_empty()`) and
/// the `=>` of a match arm start a new expression.
fn continues_an_expression(before: &str) -> bool {
    let Some(last) = before.chars().next_back() else {
        return false;
    };
    let head = &before[..before.len() - last.len_utf8()];
    match last {
        '!' => head.ends_with(continues_identifier),
        '>' => !head.ends_with('='),
        ')' | ']' | '}' => true,
        other => continues_identifier(other),
    }
}

/// An index literal without its integer type suffix: `1usize` is `1`.
fn unsuffixed_index(index: &str) -> &str {
    let digits = index.len() - index.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    match &index[digits..] {
        "usize" | "u8" | "u16" | "u32" | "u64" | "u128" | "isize" | "i8" | "i16" | "i32"
        | "i64" | "i128" => &index[..digits],
        _ => index,
    }
}

/// #23363: the element count of the array literal at `open..=close` when
/// `.len()` or `.is_empty()` is called on it, and the byte offset after that
/// call. The call reads how many elements there are, never one of them, so
/// `[Error::Empty].len()` compares `1`. `None` without the call, and
/// `Some(None)` when the call is there but the literal is not read (a repeat,
/// `[x; n]`).
fn literal_length(
    text: &str,
    masked: &str,
    open: usize,
    close: usize,
) -> Option<Option<(String, usize)>> {
    let after = masked[close + 1..]
        .trim_start()
        .strip_prefix('.')?
        .trim_start();
    let (rest, is_empty) = match after.strip_prefix("len") {
        Some(rest) => (rest, false),
        None => (after.strip_prefix("is_empty")?, true),
    };
    let rest = rest
        .trim_start()
        .strip_prefix('(')?
        .trim_start()
        .strip_prefix(')')?;
    let Some(elements) = literal_elements(&text[open..=close]) else {
        return Some(None);
    };
    let count = elements.len();
    let value = if is_empty {
        (count == 0).to_string()
    } else {
        count.to_string()
    };
    Some(Some((value, masked.len() - rest.len())))
}

/// What [`record_field_projection`] read at one brace.
enum RecordField {
    /// No struct literal with a field read here.
    None,
    /// A `Path { .. }.field` spelling starting at this offset that could not
    /// be read as written.
    Unread(usize),
    /// The byte range of the projection and the field value it keeps.
    Kept(usize, usize, String),
}

/// #23363: the `Path { f: a, g: b }.f` projection whose brace opens at
/// `open`: the byte range from the path to the field name, and the one field
/// value it keeps. The parser reads the literal, so a block (`else { b }.n`)
/// or a match body is never one. `None` when the field is not written out
/// (a `..base` supplies it), or when `.f(` calls a method.
fn record_field_projection(text: &str, masked: &str, open: usize) -> RecordField {
    let Some((start, close, end, name)) = record_field_spelling(masked, open) else {
        return RecordField::None;
    };
    match record_field_value(&text[start..=close], name) {
        Some(value) => RecordField::Kept(start, end, value),
        None => RecordField::Unread(start),
    }
}

/// The spelling half of [`record_field_projection`]: the start of the struct
/// path, the closing brace, the end of the field name and the name, read from
/// the mask alone.
fn record_field_spelling(masked: &str, open: usize) -> Option<(usize, usize, usize, &str)> {
    let before = masked[..open].trim_end();
    if !before.ends_with(continues_identifier) {
        return None;
    }
    // The struct path: names joined by `::`.
    let mut start = before.len();
    loop {
        let name = before[..start].trim_end_matches(continues_identifier).len();
        if name == start {
            return None;
        }
        start = name;
        match before[..start].trim_end().strip_suffix("::") {
            Some(parent) if parent.trim_end().ends_with(continues_identifier) => {
                start = parent.trim_end().len();
            }
            Some(_) => return None,
            None => break,
        }
    }
    let lead = before[..start].trim_end();
    if continues_an_expression(lead) || lead.ends_with('.') {
        return None;
    }
    let close = closing_bracket(masked, open)?;
    let field = masked[close + 1..]
        .trim_start()
        .strip_prefix('.')?
        .trim_start();
    let length = field.len() - field.trim_start_matches(continues_identifier).len();
    let (name, after) = field.split_at(length);
    // `.f(` calls a method, and `.r#type` is a raw name this scan cut short.
    if name.is_empty() || after.starts_with('#') || after.trim_start().starts_with(['(', ':']) {
        return None;
    }
    Some((start, close, masked.len() - after.len(), name))
}

/// The value half of [`record_field_projection`]: the written value of field
/// `name` in the struct literal `literal`, as the parser reads it.
fn record_field_value(literal: &str, name: &str) -> Option<String> {
    use ra_ap_syntax::{AstNode, ast};

    if literal.contains("#[") {
        return None;
    }
    let source = format!("fn f() {{ let _ = {literal}; }}");
    let parse = crate::analysis::syntax::parse_clean_source_file(&source)?;
    let value = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()?;
    let ast::Expr::RecordExpr(record) = value else {
        return None;
    };
    let mut fields = record.record_expr_field_list()?.fields();
    fields.find_map(|field| {
        (field.field_name()?.text() == name).then(|| match field.expr() {
            Some(expr) => expr.syntax().text().to_string(),
            None => name.to_string(),
        })
    })
}

/// The byte offset of the bracket that closes the one at `open`.
fn closing_bracket(masked: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, ch) in masked[open..].char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Element `index` of the tuple or array `literal`, as the parser splits it,
/// so a generic comma or a comparison cannot move an element. `None` when the
/// text does not parse as one, repeats (`[x; n]`) or carries an attribute.
fn literal_element(literal: &str, index: usize) -> Option<String> {
    literal_elements(literal)?.into_iter().nth(index)
}

/// Every element of the tuple or array `literal`, read through any
/// parentheses that only group it (`((a, b,))`).
fn literal_elements(literal: &str) -> Option<Vec<String>> {
    use ra_ap_syntax::{AstNode, SyntaxKind, ast};

    if literal.contains("#[") {
        return None;
    }
    let source = format!("fn f() {{ let _ = {literal}; }}");
    let parse = crate::analysis::syntax::parse_clean_source_file(&source)?;
    let value = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()?;
    let mut value = value;
    while let ast::Expr::ParenExpr(paren) = value {
        value = paren.expr()?;
    }
    let text = |element: ast::Expr| element.syntax().text().to_string();
    match value {
        ast::Expr::TupleExpr(tuple) => Some(tuple.fields().map(text).collect()),
        ast::Expr::ArrayExpr(array)
            if !array
                .syntax()
                .children_with_tokens()
                .any(|child| child.kind() == SyntaxKind::SEMICOLON) =>
        {
            Some(array.exprs().map(text).collect())
        }
        _ => None,
    }
}

/// #7063: whether some spelling of the error variant `variant_path`
/// (`ConfigError::MissingEquals`) in `text` carries a payload, a `(..)` or
/// `{ .. }` right after the path. A changed construction that carries one may
/// change only that payload, which a variant-only oracle cannot see. The read
/// is a superset on purpose: any payload-carrying spelling counts, so a
/// caller that withholds variant-only credit on a payload fails closed.
pub(in crate::analysis) fn variant_carries_payload(text: &str, variant_path: &str) -> bool {
    let Some(variant) = variant_path.rsplit("::").next().filter(|v| !v.is_empty()) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    masked.match_indices(variant).any(|(start, _)| {
        let end = start + variant.len();
        let before_ok = !masked[..start]
            .chars()
            .next_back()
            .is_some_and(continues_identifier);
        let after = &masked[end..];
        let after_ok = !after.chars().next().is_some_and(continues_identifier);
        before_ok && after_ok && after.trim_start().starts_with(['(', '{'])
    })
}

/// The error variant an `Option` conversion supplies (#6695, #21893):
/// `<receiver>.ok_or(Type::Variant)?`, `<receiver>.ok_or_else(|| ..)?`, or
/// a tail `<receiver>.ok_or(Type::Variant)` / `ok_or_else` without `?` (not a
/// `let` binding). A semicolon-terminated statement without `?` binds or
/// discards the `Result` and is rejected. On `None` the conversion error is
/// the changed identity.
///
/// Fail-closed (`None`) unless every condition holds:
/// - exactly one `.ok_or(`/`.ok_or_else(` call in the text, at delimiter
///   depth zero (not inside a call argument, closure body or block);
/// - the call's closing paren ends the statement value (an optional `?`
///   may follow, then only an optional `;` after the whole statement);
/// - no `|` sits at depth zero before the call (a closure head would make
///   the `?` return from the closure, not the function);
/// - the argument is a qualified variant path (`Type::Variant`, upper-case
///   final segment), optionally with one balanced `(...)` or `{...}`
///   payload, and for `ok_or_else` it is the body of a parameterless `||`
///   closure.
///
/// Whether the line itself sits inside a closure or async block of the
/// owner is a body-level question the caller decides (see
/// `flow::question_mark_returns_from_owner`).
pub(in crate::analysis) fn question_mark_error_variant(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let had_trailing_semicolon = trimmed.ends_with(';');
    let statement = trimmed.strip_suffix(';').unwrap_or(trimmed).trim_end();
    let had_question_mark = statement.ends_with('?');
    if had_trailing_semicolon && !had_question_mark {
        return None;
    }
    let body = statement.strip_suffix('?').unwrap_or(statement);
    if !had_question_mark && !had_trailing_semicolon && body.trim_start().starts_with("let ") {
        return None;
    }
    let names = [".ok_or_else(", ".ok_or("];
    let (call_at, name) = names
        .iter()
        .find_map(|name| body.rfind(name).map(|at| (at, *name)))?;
    if names.iter().map(|n| body.matches(n).count()).sum::<usize>() != 1 {
        return None;
    }
    let receiver = &body[..call_at];
    if receiver.trim().is_empty() || !depth_zero_without_pipe(receiver) {
        return None;
    }
    let open = call_at + name.len() - 1;
    let argument = delimited_contents_at(body, open)?;
    // The call's closing paren must be the last character before `?`.
    if open + argument.len() + 2 != body.len() {
        return None;
    }
    let argument = argument.trim();
    let value = if name == ".ok_or_else(" {
        argument.strip_prefix("||")?.trim()
    } else {
        argument
    };
    let head: String = value
        .chars()
        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == ':')
        .collect();
    let payload = value[head.len()..].trim();
    let payload_ok = balanced_variant_payload_spans_remainder(payload);
    let values = enum_variant_values(&head);
    (payload_ok && values.len() == 1 && values[0] == head).then_some(head)
}

/// Every delimiter opened in `text` is closed again and no `|` sits at depth
/// zero: the text after it starts back at statement level, outside any
/// closure head.
fn depth_zero_without_pipe(text: &str) -> bool {
    let mut depth = 0i32;
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            '|' if depth == 0 => return false,
            _ => {}
        }
    }
    depth == 0
}

/// The enclosing `Err(..)` / `Err::<T, E>(..)` construction of a changed
/// payload line (#18602).
///
/// rustfmt puts a long payload on its own line:
///
/// ```text
/// return Err(
///     PayError::Code(8),
/// );
/// ```
///
/// A change confined to `PayError::Code(8),` leaves no `Err(` on the changed
/// line, so the RIPR-SPEC-0106 sibling-variant gate had no variant to bind
/// and any exact error pin on another variant confirmed it. This returns the
/// text of the innermost `Err` call in `body` that opens on an earlier line,
/// still covers `line`, names one exact variant, and whose variant the
/// changed line itself begins with. A payload computed by a `match`, block
/// or conversion, or a later line inside the payload, gets `None`, so the
/// caller keeps its existing reading.
///
/// `body` is the owner's source text starting at `body_start_line`; `line`
/// and `body_start_line` are 1-based file lines.
pub(in crate::analysis) fn enclosing_err_construction(
    body: &str,
    body_start_line: usize,
    line: usize,
    changed_text: &str,
) -> Option<String> {
    use ra_ap_syntax::{AstNode, ast};

    let offset = line.checked_sub(body_start_line)?;
    // Byte offset where the changed line starts: just past the `offset`-th
    // newline. A call opens on an earlier line exactly when it starts before
    // this byte, and covers the changed line when it ends at or after it.
    // Computing it once keeps the lookup linear in the body size instead of
    // rescanning the body from byte zero for both ends of every call.
    let line_start = body.match_indices('\n').nth(offset.checked_sub(1)?)?.0 + 1;
    let parse = crate::analysis::syntax::parse_clean_source_file(body)?;
    let call = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| {
            let range = call.syntax().text_range();
            usize::from(range.start()) < line_start && usize::from(range.end()) >= line_start
        })
        .filter(|call| {
            call.expr()
                .is_some_and(|callee| callee_is_err(&callee.syntax().text().to_string()))
        })
        .min_by_key(|call| call.syntax().text_range().len())?;
    let text = call.syntax().text().to_string();
    let variant = exact_error_variant(&text)?;
    changed_text
        .trim()
        .strip_prefix(variant.as_str())
        .is_some_and(|rest| !rest.starts_with(continues_identifier))
        .then_some(text)
}

/// #18602: a call spelled over several lines (`Err(\n    E::V(8),\n)`) in
/// the one-line form a test writes (`Err(E::V(8))`): whitespace runs collapse
/// to one space, none is kept inside a bracket's edge, and a trailing comma
/// before a closing bracket is dropped. Text holding a string or char literal
/// only has its whitespace runs collapsed, so a literal's brackets and commas
/// are never rewritten.
pub(in crate::analysis) fn one_line_call_text(text: &str) -> String {
    let squashed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.contains(['"', '\'']) {
        return squashed;
    }
    let mut out = String::with_capacity(squashed.len());
    for character in squashed.chars() {
        if matches!(character, ')' | ']' | '}') {
            while out.ends_with(' ') || out.ends_with(',') {
                out.pop();
            }
        }
        if character == ' ' && (out.ends_with('(') || out.ends_with('[') || out.ends_with('{')) {
            continue;
        }
        out.push(character);
    }
    out
}

/// `Err`, `Result::Err`, `std::result::Result::Err` or `core::..` spelled as
/// a callee, with or without a turbofish.
fn callee_is_err(callee: &str) -> bool {
    let squashed: String = callee.split_whitespace().collect();
    let path = squashed.split("::<").next().unwrap_or_default();
    matches!(
        path,
        "Err" | "Result::Err" | "std::result::Result::Err" | "core::result::Result::Err"
    )
}

#[cfg(test)]
mod tests;
