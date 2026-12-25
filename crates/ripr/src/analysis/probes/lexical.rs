use crate::analysis::extract::{mask_comments_and_strings, mask_with_string_delimiter_quotes};
use crate::domain::ProbeFamily;

pub fn classify_changed_line(text: &str) -> Vec<ProbeFamily> {
    let text = text.trim_start();
    // #8389: an `impl` header declares bounds and runs nothing. `Self: Sized`
    // only looks like a field and `Fn(u8)` only looks like a call, so no
    // runtime family applies; the changed header stays one `static_unknown`.
    if super::classify::is_item_header(text.trim()) {
        return vec![ProbeFamily::StaticUnknown];
    }
    // #14429: a `type` item (`type Eq: CmpEq;`) declares a type; its bound
    // only looks like a constructed field.
    if super::classify::is_type_item_declaration(text) {
        return vec![ProbeFamily::StaticUnknown];
    }
    // Masked once: comments between `pub` and `const` (`pub /* note */`)
    // must not hide a declaration, and string/comment contents must not
    // mint behavioral families downstream.
    let masked = mask_comments_and_strings(text);
    // #14181: `const { assert!(N <= 249) };` is checked when the function is
    // instantiated. A violating input fails to build, so no test can pass a
    // value across its comparison and no runtime family applies.
    if is_inline_const_assertion(text, &masked) {
        return vec![ProbeFamily::StaticUnknown];
    }
    // #15933: `compile_error!(..)` stops the build. No test runs past it, so
    // it is no call to delete and writes no log line.
    if is_compile_error_line(text) {
        return vec![ProbeFamily::StaticUnknown];
    }
    if is_constant_declaration(&masked) {
        return classify_constant_declaration(&masked);
    }
    let mut out = Vec::new();
    if has_predicate_shape(text) {
        out.push(ProbeFamily::Predicate);
    }
    if has_error_shape(text) {
        out.push(ProbeFamily::ErrorPath);
    }
    if has_return_shape(text) {
        out.push(ProbeFamily::ReturnValue);
    }
    if has_effect_shape(text) {
        out.push(ProbeFamily::SideEffect);
    }
    if has_call_shape(text) && !is_local_accumulator_assignment(&masked) {
        out.push(ProbeFamily::CallDeletion);
    }
    if has_field_shape(text) {
        out.push(ProbeFamily::FieldConstruction);
    }
    if text.starts_with("match ") || has_match_arm_arrow(&masked) {
        out.push(ProbeFamily::MatchArm);
    }
    // #16126 / RIPR-SPEC-0096: a wildcard-discard `let` whose initializer is a
    // call is still probed as call deletion so the infection stage can apply
    // the shared discard predicate. `starts_with_binding_or_control` blocks
    // call shape on the full line, so this path runs after the usual rules.
    if crate::analysis::classify::is_wildcard_discard_binding(text)
        && wildcard_discard_initializer_has_call(text)
    {
        out.retain(|family| *family != ProbeFamily::StaticUnknown);
        if !out.contains(&ProbeFamily::CallDeletion) {
            out.push(ProbeFamily::CallDeletion);
        }
    }
    if out.is_empty() {
        out.push(ProbeFamily::StaticUnknown);
    }
    out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    out.dedup_by(|a, b| a.as_str() == b.as_str());
    out
}

/// Classify a constant (`const`/`static`) declaration line. `text` is the
/// string/comment-masked line, so literal data and comments never reach
/// the matchers.
///
/// FIX #3719: declaration syntax never reads as behavior — the
/// `pub(crate)` parens and `: Type` colon are gated absolutely, so no
/// `call_deletion` or `field_construction` family ever attaches, whatever
/// the initializer. Behavioral families come from the initializer span
/// only (masked text after the top-level `=`), so a type annotation such
/// as `NoneType` cannot mint `ReturnValue` while a genuine threshold
/// (`a > b`) still reads `Predicate`. `StaticUnknown` is always added
/// for the declared-flow limitation.
fn classify_constant_declaration(text: &str) -> Vec<ProbeFamily> {
    let scan = initializer_span(text);
    let mut out = Vec::new();
    if has_predicate_shape(scan) {
        out.push(ProbeFamily::Predicate);
    }
    if has_error_shape(scan) {
        out.push(ProbeFamily::ErrorPath);
    }
    if has_return_shape(scan) {
        out.push(ProbeFamily::ReturnValue);
    }
    if has_effect_shape(scan) {
        out.push(ProbeFamily::SideEffect);
    }
    if scan.starts_with("match ") || has_match_arm_arrow(scan) {
        out.push(ProbeFamily::MatchArm);
    }
    out.push(ProbeFamily::StaticUnknown);
    out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    out.dedup_by(|a, b| a.as_str() == b.as_str());
    out
}

/// Span of a constant initializer: masked text after the declaration's
/// top-level `=`. Depth-tracked so `==`, `=>`, `>=`, `<=`, `!=`, and
/// bracketed `=` never split. Falls back to the whole line when no
/// top-level `=` exists (same as matching the full line).
fn initializer_span(masked: &str) -> &str {
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth > 0 => depth -= 1,
            b'=' if depth == 0
                && bytes.get(index + 1) != Some(&b'=')
                && bytes.get(index + 1) != Some(&b'>')
                && (index == 0 || !matches!(bytes[index - 1], b'=' | b'!' | b'>' | b'<')) =>
            {
                return &masked[index + 1..];
            }
            _ => {}
        }
        index += 1;
    }
    masked
}

/// Whether a masked line carries a match-arm `=>`. An arrow counts when no
/// delimiter encloses it on this line (`Some(v) => v + 1,`, `}) => break,`)
/// or when its innermost enclosing delimiter is an arm block: the brace
/// after a `match` scrutinee (`.map(|x| match x { A => 1 })`) or the rule
/// brace of a `macro_rules!` definition. An arrow inside any other group is
/// macro input (`buf_try_get_impl!(be => self, ..)`, `hash_map!{k => v}`,
/// `route!(key => match value)`), not an arm. Strings and comments are
/// already masked.
fn has_match_arm_arrow(masked: &str) -> bool {
    if !masked.contains("=>") {
        return false;
    }
    // One entry per open delimiter: whether arrows directly inside it are arms.
    let mut groups: Vec<bool> = Vec::new();
    let mut arms_follow = false;
    let chars: Vec<char> = masked.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        if crate::analysis::is_name_letter(current) || current == '_' {
            let start = index;
            while index < chars.len()
                && (crate::analysis::is_name_letter(chars[index]) || chars[index] == '_')
            {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            if word == "match" || (word == "macro_rules" && chars.get(index) == Some(&'!')) {
                arms_follow = true;
            }
            continue;
        }
        match current {
            '{' => {
                groups.push(arms_follow);
                arms_follow = false;
            }
            '(' | '[' => groups.push(false),
            ')' | ']' | '}' => {
                groups.pop();
            }
            '=' if chars.get(index + 1) == Some(&'>') => {
                if groups.last().copied().unwrap_or(true) {
                    return true;
                }
                index += 1;
            }
            _ => {}
        }
        index += 1;
    }
    false
}

fn has_predicate_shape(text: &str) -> bool {
    // Guard against assertion-shaped probes (#2131): a line like
    // `debug_assert!(x > 5)` would match the ` > ` predicate token and be
    // misclassified as a Predicate probe. The guidance would then say
    // "Add boundary tests for below, equal, and above the changed threshold"
    // — meaningless advice for an assertion that has no threshold semantics.
    // Mirror the existing guard in has_call_shape (line 125).
    if is_assertion_macro(text) {
        return false;
    }
    text.contains(" if ")
        || text.starts_with("if ")
        || text.starts_with("while ")
        || text.contains(" >= ")
        || text.contains(" <= ")
        || text.contains(" > ")
        || text.contains(" < ")
        || text.contains(" == ")
        || text.contains(" != ")
        || text.contains("&&")
        || has_logical_or(text)
}

/// Whether the line carries a logical `||`. An empty-parameter closure head
/// (`unwrap_or_else(|| x)`, `thread::spawn(move || x)`) spells the same two
/// characters but is no predicate (#10259). A binary `||` always has a left
/// operand, so a `||` that follows `(`, `,`, `=`, `{`, `[`, `;`, `:`, `=>`, a
/// single `&` (a closure reference) or the `move`/`async` keyword can only open
/// a closure. A line that starts with `||` is a wrapped boolean continuation (`    || other_condition`) and stays a logical or.
fn has_logical_or(text: &str) -> bool {
    let mut from = 0;
    while let Some(found) = text[from..].find("||") {
        let at = from + found;
        let before = text[..at].trim_end();
        let closure_head = before.ends_with(['(', ',', '=', '{', '[', ';', ':'])
            || before.ends_with("=>")
            || (before.ends_with('&') && !before.ends_with("&&"))
            || ["move", "async"].iter().any(|keyword| {
                before.strip_suffix(keyword).is_some_and(|rest| {
                    !rest.ends_with(|c: char| {
                        crate::analysis::is_name_letter(c) || c == '_' || c == '#'
                    })
                })
            });
        if !closure_head {
            return true;
        }
        from = at + 2;
    }
    false
}

fn has_return_shape(text: &str) -> bool {
    text.starts_with("return ")
        || text.contains(" Ok(")
        || text.starts_with("Ok(")
        || text.contains(" Some(")
        || text.starts_with("Some(")
        || text.contains("None")
        || text.contains("return")
}

fn has_error_shape(text: &str) -> bool {
    has_explicit_error_marker(text) || contains_question_operator(text)
}

fn has_explicit_error_marker(text: &str) -> bool {
    text.contains("Err(")
        || text.contains("Error::")
        || text.contains("map_err")
        || text.contains("bail!")
        || text.contains("anyhow!")
}

/// #9866: classify a changed line against the old line it replaced. A line
/// whose only error evidence is a trailing `?` and whose edit is a selector
/// swap (`min_by_key` to `max_by_key`, `first` to `last`) changed which
/// element is chosen, not an error arm: the `?` only propagates the empty
/// case. The error-path family is withheld, and the line abstains as
/// `static_unknown` unless another family still applies. Every other edit
/// keeps `classify_changed_line` unchanged.
pub fn classify_changed_line_against(text: &str, removed: Option<&str>) -> Vec<ProbeFamily> {
    let families = classify_changed_line(text);
    let selector_edit = removed.is_some_and(|removed| is_selector_swap(removed, text));
    if !selector_edit
        || !families.contains(&ProbeFamily::ErrorPath)
        || has_explicit_error_marker(&mask_comments_and_strings(text.trim_start()))
    {
        return families;
    }
    let mut out: Vec<ProbeFamily> = families
        .into_iter()
        .filter(|family| *family != ProbeFamily::ErrorPath && *family != ProbeFamily::StaticUnknown)
        .collect();
    if out.is_empty() {
        out.push(ProbeFamily::StaticUnknown);
    }
    out
}

/// Selector method pairs whose swap changes which element is returned.
const SELECTOR_NAMES: [&str; 12] = [
    "min",
    "max",
    "min_by",
    "max_by",
    "min_by_key",
    "max_by_key",
    "first",
    "last",
    "next",
    "next_back",
    "find",
    "rfind",
];

/// Whether `new` differs from `old` only by one selector method name replaced
/// by another. The differing span is widened to whole identifiers, so
/// `min_by_key` against `max_by_key` compares as words, not as `in` and `ax`.
fn is_selector_swap(old: &str, new: &str) -> bool {
    // Masked first: a string or comment spelled like a selector is not one.
    let (old, new) = (
        mask_comments_and_strings(old),
        mask_comments_and_strings(new),
    );
    let (old, new) = (old.trim(), new.trim());
    if old == new {
        return false;
    }
    let (old_chars, new_chars): (Vec<char>, Vec<char>) =
        (old.chars().collect(), new.chars().collect());
    let limit = old_chars.len().min(new_chars.len());
    let mut prefix = 0;
    while prefix < limit && old_chars[prefix] == new_chars[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < limit - prefix
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    let word_span = |chars: &[char]| {
        let mut start = prefix;
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        let mut end = chars.len() - suffix;
        while end < chars.len() && is_word(chars[end]) {
            end += 1;
        }
        // A selector is a method call: `.name(`. A local, field or argument
        // spelled like one is not.
        let before = chars[..start].iter().rev().find(|c| !c.is_whitespace());
        let after = chars[end..].iter().find(|c| !c.is_whitespace());
        let word = chars[start..end].iter().collect::<String>();
        (before == Some(&'.') && after == Some(&'(')).then_some(word)
    };
    match (word_span(&old_chars), word_span(&new_chars)) {
        (Some(old_word), Some(new_word)) => {
            SELECTOR_NAMES.contains(&old_word.as_str())
                && SELECTOR_NAMES.contains(&new_word.as_str())
                && old_word != new_word
        }
        _ => false,
    }
}

fn contains_question_operator(text: &str) -> bool {
    text.contains("?;")
        || text.contains("?.")
        || text.contains("?,")
        || text.contains("?)")
        || text.contains("? ")
        || text.ends_with('?')
}

fn has_effect_shape(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        ".save(",
        ".publish(",
        ".persist(",
        ".send(",
        ".dispatch(",
        ".notify(",
        ".enqueue(",
        ".write(",
        ".insert(",
        ".push(",
        ".remove(",
        ".delete(",
        ".emit(",
        ".increment(",
        ".replace(",
        ".clear(",
        ".extend(",
        ".store(",
        ".commit(",
        ".upsert(",
        ".configure(",
        ".set_option(",
        ".set_default(",
        ".set_var(",
        "config.",
        "settings.",
        "metrics.",
        "log::",
        "tracing::",
        "println!(",
        "eprintln!(",
        "trace!(",
        "debug!(",
        "info!(",
        "warn!(",
        "error!(",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Whether the text begins with an assertion macro invocation (#2131).
/// These lines are never predicate probes — they are assertions that should
/// route to the default guidance ("Strengthen the related assertion so it
/// discriminates the changed behavior") rather than the predicate guidance
/// ("Add boundary tests for below, equal, and above the changed threshold").
fn is_assertion_macro(text: &str) -> bool {
    let trimmed = text.trim_start();
    [
        "assert!",
        "assert_eq!",
        "assert_ne!",
        "debug_assert!",
        "debug_assert_eq!",
        "debug_assert_ne!",
        "ensure!",
        "panic!",
        "unreachable!",
        "unimplemented!",
        "todo!",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix))
}

fn has_call_shape(text: &str) -> bool {
    !is_constant_declaration(text)
        && !is_tuple_type_declaration(text)
        && !parens_are_only_visibility(text)
        && text.contains('(')
        && text.contains(')')
        && !is_function_signature(text)
        && !text.contains("assert")
        && !has_return_shape(text)
        && !starts_with_binding_or_control(text)
        && !text.trim_end().ends_with(',')
        && call_prefix_is_named(text)
}

/// Whether the only parentheses on the line are a restricted visibility
/// (`pub(crate) struct Holder<'a> {`, `pub(super) use a::b;`). The
/// visibility is declaration syntax, so `pub` must not read as a callee.
fn parens_are_only_visibility(text: &str) -> bool {
    strip_pub_visibility(skip_outer_attributes(text.trim())).is_some_and(|rest| !rest.contains('('))
}

/// Tuple enum variants and tuple structs are declarations, not executable
/// calls (#3740, #3749). `Invalid(String)`, `struct Wrap(PathBuf);`, and
/// `pub struct Wrapper(pub String);` must not become `call_deletion` probes.
/// Generics between the name and the tuple (`Foo<T>(pub T)`) belong to the
/// declaration. A same-line outer attribute (`#[derive(Clone)] struct ...`)
/// and a tuple-struct `where` tail are still the declaration. A value
/// argument (`NotFound(id)`, `Foo(value)`) and an expression statement
/// (`Invalid(msg);`) stay calls. `Err` / `Ok` / `Some` are constructors,
/// not variant declarations.
fn is_tuple_type_declaration(text: &str) -> bool {
    let mut rest = skip_outer_attributes(text.trim());
    if let Some(after_visibility) = strip_pub_visibility(rest) {
        rest = after_visibility.trim_start();
    }
    let struct_form = if let Some(after_struct) = rest.strip_prefix("struct ") {
        rest = after_struct.trim_start();
        true
    } else {
        false
    };
    let Some((name, after_name)) = take_rust_ident(rest) else {
        return false;
    };
    if matches!(name, "Err" | "Ok" | "Some") {
        return false;
    }
    if !name.starts_with(|ch: char| ch.is_ascii_uppercase()) {
        return false;
    }
    let mut after_name = after_name.trim_start();
    if after_name.starts_with('<') {
        let Some(skipped) = skip_balanced_generics(after_name) else {
            return false;
        };
        after_name = skipped.trim_start();
    }
    let Some(after_open) = after_name.strip_prefix('(') else {
        return false;
    };
    let Some((inner, tail)) = split_matching_paren(after_open) else {
        return false;
    };
    if !type_argument_list(inner) {
        return false;
    }
    let tail = tail.trim();
    if struct_form {
        return tail.is_empty() || tail == ";" || is_where_clause(tail);
    }
    if tail.is_empty() || tail == "," || tail == "}" || tail == "}," {
        return true;
    }
    numeric_discriminant(tail)
}

/// `#[...]` / `#![...]` prefixes on the same line as a declaration.
/// A line that is not an attribute is returned unchanged.
fn skip_outer_attributes(text: &str) -> &str {
    let mut rest = text.trim_start();
    loop {
        let Some(after_hash) = rest.strip_prefix('#') else {
            return rest;
        };
        let after_inner = after_hash.strip_prefix('!').unwrap_or(after_hash);
        let Some(inside) = after_inner.trim_start().strip_prefix('[') else {
            return rest;
        };
        let Some(after_attr) = skip_balanced_delims(inside, '[', ']') else {
            return rest;
        };
        rest = after_attr.trim_start();
    }
}

fn skip_balanced_delims(text: &str, open: char, close: char) -> Option<&str> {
    let mut depth = 1usize;
    for (index, ch) in text.char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(&text[index + ch.len_utf8()..]);
            }
        }
    }
    None
}

fn is_where_clause(tail: &str) -> bool {
    let Some(after) = tail.strip_prefix("where") else {
        return false;
    };
    // A `where` bound needs no whitespace after the keyword (`where'a: 'b`,
    // `where[T; 4]: Clone`). Only a trailing identifier character means the
    // line names something else (`whereabouts`, `where_clause`).
    after.is_empty()
        || after.starts_with(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
}

fn numeric_discriminant(tail: &str) -> bool {
    let Some(after_eq) = tail.strip_prefix('=') else {
        return false;
    };
    let mut text = after_eq.trim();
    if let Some(without_comma) = text.strip_suffix(',') {
        text = without_comma.trim();
    }
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn strip_pub_visibility(text: &str) -> Option<&str> {
    let rest = text.trim_start();
    let after_pub = rest.strip_prefix("pub")?;
    // Do not trim before the word-boundary check. `pub struct` has a space
    // after `pub`; trimming it makes `struct` look like an identifier suffix.
    if let Some(after_paren) = after_pub.strip_prefix('(') {
        let (_, after_visibility) = split_matching_paren(after_paren)?;
        return Some(after_visibility);
    }
    if after_pub.is_empty() || after_pub.starts_with(|ch: char| ch.is_whitespace()) {
        return Some(after_pub);
    }
    None
}

fn take_rust_ident(text: &str) -> Option<(&str, &str)> {
    let mut end = 0usize;
    for (index, ch) in text.char_indices() {
        let ok = if index == 0 {
            ch == '_' || ch.is_alphabetic()
        } else {
            ch == '_' || crate::analysis::is_name_letter(ch)
        };
        if !ok {
            break;
        }
        end = index + ch.len_utf8();
    }
    if end == 0 {
        None
    } else {
        Some((&text[..end], &text[end..]))
    }
}

fn split_matching_paren(text: &str) -> Option<(&str, &str)> {
    let mut depth = 1usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[..index], &text[index + ch.len_utf8()..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// Text after a `<...>` generic argument list, or `None` when the brackets
/// do not close. Nested `Foo<Bar<T>>` stays inside the declaration name.
fn skip_balanced_generics(text: &str) -> Option<&str> {
    let inner = text.trim_start().strip_prefix('<')?;
    let mut depth = 1usize;
    for (index, ch) in inner.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&inner[index + ch.len_utf8()..]);
                }
            }
            _ => {}
        }
    }
    None
}

const TYPE_ARGUMENT_WORDS: &[&str] = &[
    "str", "bool", "char", "dyn", "mut", "const", "i8", "i16", "i32", "i64", "i128", "isize", "u8",
    "u16", "u32", "u64", "u128", "usize", "f32", "f64",
];

fn type_argument_list(inner: &str) -> bool {
    let text = inner.trim();
    if text.is_empty() {
        return false;
    }
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace()
            || matches!(
                byte,
                b'&' | b',' | b'<' | b'>' | b'[' | b']' | b'(' | b')' | b'*'
            )
        {
            index += 1;
            continue;
        }
        if byte == b':' {
            if bytes.get(index + 1) == Some(&b':') {
                index += 2;
                continue;
            }
            return false;
        }
        if byte == b'\'' {
            index += 1;
            let Some((ident, _)) = take_rust_ident(&text[index..]) else {
                return false;
            };
            index += ident.len();
            continue;
        }
        if (byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_' {
            let Some((ident, _)) = take_rust_ident(&text[index..]) else {
                return false;
            };
            if ident == "pub" {
                let Some(after_vis) = skip_field_visibility(&text[index..]) else {
                    return false;
                };
                index = text.len() - after_vis.len();
                continue;
            }
            if ident.starts_with(|ch: char| ch.is_ascii_lowercase())
                && !TYPE_ARGUMENT_WORDS.contains(&ident)
            {
                let rest = text[index + ident.len()..].trim_start();
                if !rest.starts_with("::") {
                    return false;
                }
            }
            index += ident.len();
            continue;
        }
        return false;
    }
    true
}

/// Remainder after tuple-field visibility (`pub` or `pub(...)`).
///
/// `pub String` and `pub(crate) u32` are types. A bare `pub` is not, so
/// `Foo(pub)` stays a value argument.
fn skip_field_visibility(text: &str) -> Option<&str> {
    let after_pub = text.strip_prefix("pub")?;
    let trimmed = after_pub.trim_start();
    if let Some(after_open) = trimmed.strip_prefix('(') {
        let (_, after_vis) = split_matching_paren(after_open)?;
        return Some(after_vis);
    }
    if trimmed
        .starts_with(|ch: char| ch.is_alphabetic() || matches!(ch, '_' | '&' | '\'' | '[' | '*'))
    {
        return Some(after_pub);
    }
    None
}

/// A loop-accumulator update of a bare local, `count += f(x);` or
/// `count = count + f(x);`. The call's value is consumed by the update
/// (#6677), so deleting the call is not a mutant of this line; the
/// changed behavior is the accumulator's value, which has no
/// high-confidence family yet and reads `static_unknown`, like the
/// call-free `sum += w;`. Field, deref and index targets
/// (`self.total += f(x)`, `*out += f(x)`, `v[i] += f(x)`) stay with their
/// own rules (RIPR-SPEC-0228).
fn is_local_accumulator_assignment(masked: &str) -> bool {
    let line = masked.trim();
    // `count += 1; notify(x);` holds a second statement whose call can be
    // deleted; only a line that is one statement is judged here. A block's
    // closing braces after it (`total += f(x); }`) are not a statement.
    let statement = line.trim_end_matches(|ch: char| ch == '}' || ch.is_whitespace());
    if statement.trim_end_matches(';').contains(';') {
        return false;
    }
    let target_len = line
        .chars()
        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
        .map(char::len_utf8)
        .sum::<usize>();
    if target_len == 0 || line.starts_with(|ch: char| ch.is_ascii_digit()) {
        return false;
    }
    let target = &line[..target_len];
    if matches!(
        target,
        "let" | "return" | "if" | "while" | "for" | "match" | "self"
    ) {
        return false;
    }
    let rest = line[target_len..].trim_start();
    const COMPOUND: [&str; 10] = ["<<=", ">>=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^="];
    if COMPOUND.iter().any(|operator| rest.starts_with(operator)) {
        return true;
    }
    // `count = count + f(x)`: a plain `=` (not `==`) whose right side opens
    // with the same bare name followed by a binary operator.
    let Some(value) = rest.strip_prefix('=') else {
        return false;
    };
    if value.starts_with('=') {
        return false;
    }
    let Some(after) = value.trim_start().strip_prefix(target) else {
        return false;
    };
    if after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_') {
        return false;
    }
    let after = after.trim_start();
    after.starts_with(['+', '-', '*', '/', '%', '&', '|', '^'])
        || after.starts_with("<<")
        || after.starts_with(">>")
}

/// A changed line that calls something only to feed a bare local
/// accumulator (`total += compute(x);`). It replaces a removed
/// `call_deletion` line (`total = compute(x);`) without leaving that call
/// deletable, so diff pairing treats the two as the same edit.
fn is_accumulator_call_update(text: &str) -> bool {
    let text = text.trim_start();
    has_call_shape(text) && is_local_accumulator_assignment(&mask_comments_and_strings(text))
}

/// Callee paths on a line in source order: `compute` in `compute(x)`,
/// `out.push_str` in `out.push_str(..)`, `format!` in `format!(..)`. The
/// receiver stays in the path, so `a.f(x)` and `b.f(x)` differ; a method on
/// a call result keeps only its name (`count` in `.iter().count()`).
/// Strings and comments are masked first so their text names nothing.
fn callee_paths(text: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(text);
    let mut paths = Vec::new();
    for (open, _) in masked.match_indices('(') {
        let before = masked[..open].trim_end();
        let (before, bang) = match before.strip_suffix('!') {
            Some(rest) => (rest, "!"),
            None => (before, ""),
        };
        let start = before
            .char_indices()
            .rev()
            .take_while(|(_, ch)| {
                crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '.' | ':')
            })
            .last()
            .map_or(before.len(), |(index, _)| index);
        let path = before[start..].trim_start_matches(['.', ':']);
        let named = path.rsplit(['.', ':']).next().is_some_and(|name| {
            !name.is_empty() && !name.starts_with(|ch: char| ch.is_ascii_digit())
        });
        if named {
            paths.push(format!("{path}{bang}"));
        }
    }
    paths
}

/// Methods that append their argument to the receiver, as `+=` does.
const APPEND_METHODS: [&str; 5] = ["push_str", "push", "extend", "extend_from_slice", "append"];

/// Whether `added` rewrites the removed call line `removed` as an
/// accumulator update that keeps the removed call (#8027):
///
/// - the removed line's outermost call is consumed by the update
///   (`total = compute(x);` to `total += compute(x);`), or
/// - the removed call appends to the same accumulator and the update adds
///   the same argument calls (`out.push_str(&format!(..));` to
///   `out += &format!(..);`).
///
/// A different outer callee (`notify(total);` or `notify(compute(x));` to
/// `total += compute(x);`) or receiver (`a.f(x)` to `b.f(x)`) is a real
/// deletion of the removed call and does not pair.
pub(crate) fn is_accumulator_rewrite_of(removed: &str, added: &str) -> bool {
    if !is_accumulator_call_update(added) {
        return false;
    }
    let removed_paths = callee_paths(removed);
    let Some((outer, arguments)) = removed_paths.split_first() else {
        return false;
    };
    let added_paths = callee_paths(added);
    if added_paths.contains(outer) {
        return true;
    }
    let masked = mask_comments_and_strings(added);
    let target: String = masked
        .trim_start()
        .chars()
        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
        .collect();
    outer
        .strip_prefix(target.as_str())
        .and_then(|method| method.strip_prefix('.'))
        .is_some_and(|method| APPEND_METHODS.contains(&method))
        && !arguments.is_empty()
        && arguments == added_paths.as_slice()
}

fn starts_with_binding_or_control(text: &str) -> bool {
    ["let ", "if ", "while ", "for ", "match "]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

fn call_prefix_is_named(text: &str) -> bool {
    text.split_once('(')
        .map(|(prefix, _)| {
            prefix
                .trim_end()
                .chars()
                .next_back()
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '!'))
        })
        .unwrap_or(false)
}

fn has_field_shape(text: &str) -> bool {
    // #6676: a `let` binding's pattern and type annotation are binding
    // syntax, not a struct-literal field (`let value: u8 = parse()?;`,
    // `let (a, b): (u8, u8) = pair;`). Only the initializer after the
    // top-level `=` can construct a field (`let w = Window { start: s };`);
    // a declaration without an initializer constructs nothing. The
    // initializer is read on comment/string-masked text.
    if is_constant_declaration(text) || is_tuple_type_declaration(text) {
        return false;
    }
    if let Some(initializer) = let_binding_initializer(text) {
        return initializer.is_some_and(|scan| scan.contains(':') && !scan.contains("::"));
    }
    // #6578: a colon inside a string or comment is data, not a field
    // (`out += &format!("{:<8}{:>6}\n", ..)` constructs nothing). A line
    // with an odd number of string delimiters may start inside a string
    // (`tail", count: 3 }`), where masking would hide a real field, so it
    // keeps the raw reading (#8013).
    let (masked, quotes) = mask_with_string_delimiter_quotes(text);
    let scan = if quotes % 2 == 0 {
        masked.as_str()
    } else {
        text
    };
    scan.contains(':') && !scan.contains("::") && !is_function_signature(text)
}

/// Whether a wildcard-discard `let` statement's initializer is a deletable call.
fn wildcard_discard_initializer_has_call(text: &str) -> bool {
    let Some(Some(ref initializer)) = let_binding_initializer(text) else {
        return false;
    };
    let scan = mask_comments_and_strings(initializer.trim());
    scan.contains('(')
        && scan.contains(')')
        && !is_assertion_macro(scan.trim())
        && !has_return_shape(scan.trim())
        && call_prefix_is_named(scan.trim())
}

/// A promoted wildcard-discard `let _ = call()` must not suppress an adjacent
/// removed `call_deletion` for a different callee merely because an argument
/// identifier overlaps (#16126).
pub(in crate::analysis::probes) fn wildcard_discard_call_may_cover_removed_call(
    added: &str,
    removed: &str,
) -> bool {
    if !(crate::analysis::classify::is_wildcard_discard_binding(added.trim())
        && wildcard_discard_initializer_has_call(added))
    {
        return true;
    }
    let removed_callees = callee_paths(removed);
    if removed_callees.is_empty() {
        return false;
    }
    callee_paths(added).iter().any(|candidate| {
        removed_callees
            .iter()
            .any(|removed_callee| removed_callee == candidate)
    })
}

/// For a `let` statement line, the comment/string-masked initializer after
/// its top-level `=` (`Some(Some(..))`), or `Some(None)` when the line
/// declares without an initializer. `None` when the line is not a `let`
/// statement.
fn let_binding_initializer(text: &str) -> Option<Option<String>> {
    // Masked first: a comment between `let` and the pattern
    // (`let/* note */value`) separates the tokens like whitespace.
    let masked = mask_comments_and_strings(text.trim_start());
    if !masked
        .strip_prefix("let")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
    {
        return None;
    }
    let span = initializer_span(&masked);
    if span.len() == masked.len() {
        // No top-level `=`: `initializer_span` fell back to the whole line.
        return Some(None);
    }
    Some(Some(span.to_string()))
}

fn is_function_signature(text: &str) -> bool {
    let mut rest = text.trim_start();

    if let Some(next) = rest.strip_prefix("pub ") {
        rest = next.trim_start();
    } else if let Some(next) = rest.strip_prefix("pub(") {
        let Some((_, after_visibility)) = next.split_once(')') else {
            return false;
        };
        rest = after_visibility.trim_start();
    }

    loop {
        if let Some(next) = rest.strip_prefix("async ") {
            rest = next.trim_start();
        } else if let Some(next) = rest.strip_prefix("const ") {
            rest = next.trim_start();
        } else if let Some(next) = rest.strip_prefix("unsafe ") {
            rest = next.trim_start();
        } else if let Some(next) = rest.strip_prefix("extern ") {
            rest = strip_extern_abi(next).trim_start();
        } else {
            break;
        }
    }

    rest.starts_with("fn ")
}

fn strip_extern_abi(text: &str) -> &str {
    let text = text.trim_start();
    let Some(rest) = text.strip_prefix('"') else {
        return text;
    };
    let Some((_abi, after_quote)) = rest.split_once('"') else {
        return text;
    };
    after_quote
}

/// FIX #3719: a `const`/`static` declaration (with any visibility, including
/// `pub(crate)`) is a named value binding — its `pub(crate)` parentheses and
/// `: Type` colon are declaration syntax, not call or field-construction
/// behavior. Without this gate, `pub(crate) const X: u32 = 3;` misclassified
/// as both call_deletion and field_construction (#3719).
fn is_constant_declaration(text: &str) -> bool {
    let mut rest = text.trim_start();

    if let Some(next) = rest.strip_prefix("pub") {
        // Tolerates `pub(crate)`, `pub (crate)`, and bare `pub const`.
        let after_pub = next.trim_start();
        if let Some(rest_after_vis) = after_pub.strip_prefix('(') {
            let Some((_, after_visibility)) = rest_after_vis.split_once(')') else {
                return false;
            };
            rest = after_visibility.trim_start();
        } else {
            rest = after_pub;
        }
    }

    rest.starts_with("const ") || rest.starts_with("static ")
}

/// #14181: whether a changed line is one inline const assertion block, the
/// same reading `classify_changed_line` uses to withhold runtime families.
pub(crate) fn is_inline_const_assertion_line(text: &str) -> bool {
    let text = text.trim_start();
    is_inline_const_assertion(text, &mask_comments_and_strings(text))
}

/// #15933: whether a changed line starts with a `compile_error!` invocation
/// and holds nothing else, the same reading `classify_changed_line` uses to
/// withhold runtime families.
pub(crate) fn is_compile_error_line(text: &str) -> bool {
    text.contains("compile_error")
        && is_compile_error_invocation(&mask_keeping_literal_quotes(text.trim_start()))
}

/// [`mask_comments_and_strings`], with the opening quote of every string and
/// character literal put back. A literal after the invocation
/// (`compile_error!("x"); "old"`) is code that shares the line, so it must
/// not read as the blank a plain mask leaves; a comment still does.
fn mask_keeping_literal_quotes(text: &str) -> String {
    let mut masked = mask_comments_and_strings(text).into_bytes();
    for (open, _) in crate::analysis::extract::rust_identity_spans(text).literal_ranges {
        if let Some(byte) = masked.get_mut(open) {
            *byte = b'"';
        }
    }
    String::from_utf8_lossy(&masked).into_owned()
}

/// Masked text that is one `compile_error!` invocation: the macro, bare or
/// under `core::`/`std::`, its arguments in any delimiter, and at most a
/// closing `;`. The arguments may still be open at the end of the text (a
/// message split over lines). Code after the invocation (`compile_error!("x");
/// f(a) > 3;`) keeps the line's ordinary reading.
fn is_compile_error_invocation(masked: &str) -> bool {
    let Some(tail) = compile_error_arguments(masked.trim()) else {
        return false;
    };
    match closing_delimiter(tail) {
        Some(close) => {
            let rest = tail[close + 1..].trim();
            rest.is_empty() || rest == ";"
        }
        None => true,
    }
}

/// The text from the opening delimiter of a `compile_error!` invocation that
/// starts `masked`, or `None` when `masked` starts with anything else
/// (`my::compile_error!`, `compile_errors!`).
fn compile_error_arguments(masked: &str) -> Option<&str> {
    let name = ["::core::", "::std::", "core::", "std::"]
        .iter()
        .find_map(|path| masked.strip_prefix(path))
        .map_or(masked, str::trim_start);
    let call = name
        .strip_prefix("compile_error")?
        .trim_start()
        .strip_prefix('!')?
        .trim_start();
    call.starts_with(['(', '[', '{']).then_some(call)
}

/// Byte offset of the delimiter that closes the one `text` opens with.
fn closing_delimiter(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// #15933: 1-based lines of `source` taken up by a `compile_error!`
/// invocation, on one line or split over several. The invocation must start
/// its line and nothing but `;` may follow it on its last line, so code
/// sharing either line keeps its own reading.
pub(crate) fn compile_error_lines(source: &str) -> std::collections::BTreeSet<usize> {
    let mut lines = std::collections::BTreeSet::new();
    if !source.contains("compile_error") {
        return lines;
    }
    let masked = mask_keeping_literal_quotes(source);
    let mut offset = 0;
    let mut open_until: Option<usize> = None;
    for (index, line) in masked.split('\n').enumerate() {
        let start = offset;
        offset += line.len() + 1;
        if let Some(end) = open_until {
            lines.insert(index + 1);
            if end < offset {
                open_until = None;
            }
            continue;
        }
        let trimmed = line.trim_start();
        let Some(arguments) = compile_error_arguments(trimmed) else {
            continue;
        };
        let arguments_at = start + line.len() - arguments.len();
        let Some(close) = closing_delimiter(&masked[arguments_at..]) else {
            continue;
        };
        let close = arguments_at + close;
        let close_line_end = masked[close..]
            .find('\n')
            .map_or(masked.len(), |newline| close + newline);
        let rest = masked[close + 1..close_line_end].trim();
        if !(rest.is_empty() || rest == ";") {
            continue;
        }
        lines.insert(index + 1);
        if close >= offset {
            open_until = Some(close);
        }
    }
    lines
}

/// #14181: 1-based lines of `source` inside an inline const block that holds
/// only an assertion macro, on one line or split by rustfmt
/// (`const {` / `assert!(N <= 249);` / `};`, its arguments split too). The
/// block's first line counts only when nothing precedes `const` on it, and
/// its last line only when nothing but `;` follows the `}`, so another
/// statement sharing either line keeps its own reading.
pub(crate) fn inline_const_assertion_lines(source: &str) -> std::collections::BTreeSet<usize> {
    let mut lines = std::collections::BTreeSet::new();
    if !source.contains("const") || !source.contains("assert") {
        return lines;
    }
    let masked = mask_comments_and_strings(source);
    let bytes = masked.as_bytes();
    let line_of = |at: usize| 1 + bytes[..at].iter().filter(|byte| **byte == b'\n').count();
    let line_bounds = |at: usize| {
        let start = masked[..at].rfind('\n').map_or(0, |newline| newline + 1);
        let end = masked[at..]
            .find('\n')
            .map_or(masked.len(), |newline| at + newline);
        (start, end)
    };
    let mut search = 0;
    while let Some(found) = masked[search..].find("const") {
        let start = search + found;
        search = start + "const".len();
        if start > 0
            && ((bytes[start - 1].is_ascii_alphanumeric() || !bytes[start - 1].is_ascii())
                || bytes[start - 1] == b'_')
        {
            continue;
        }
        let after = &masked[search..];
        if !after.trim_start().starts_with('{') {
            continue;
        }
        let open = search + after.len() - after.trim_start().len();
        let mut depth = 0usize;
        let mut close = None;
        for (at, byte) in bytes.iter().enumerate().skip(open) {
            match *byte {
                b'{' | b'(' | b'[' => depth += 1,
                b'}' | b')' | b']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            continue;
        };
        let (_, close_line_end) = line_bounds(close);
        let tail = &masked[close + 1..close_line_end];
        let end = match tail.trim_start().strip_prefix(';') {
            Some(after_semicolon) => close_line_end - after_semicolon.len(),
            None => close + 1,
        };
        // Read unflattened: joining lines would let a `//` comment swallow a
        // trailing literal (`// note` / `"small"`) that makes the block a value.
        let Some(text) = source.get(start..end) else {
            continue;
        };
        if !is_inline_const_assertion(text, &masked[start..end]) {
            continue;
        }
        let (first, last) = (line_of(start), line_of(close));
        let (open_line_start, _) = line_bounds(start);
        // Read on the source, not the mask: a literal on the boundary line
        // (`}; "new"`) is code the mask would blank. Only a comment may follow.
        let alone_at_open = source
            .get(open_line_start..start)
            .is_some_and(|prefix| prefix.trim().is_empty());
        let alone_at_close = source.get(end..close_line_end).is_some_and(|tail| {
            let tail = tail.trim();
            tail.is_empty() || tail.starts_with("//")
        });
        for line in first..=last {
            let shared = (line == first && !alone_at_open) || (line == last && !alone_at_close);
            if !shared {
                lines.insert(line);
            }
        }
        search = end;
    }
    lines
}

/// A statement that is one inline const block holding only an assertion
/// macro: `const { assert!(..) };`, also `assert_eq!`/`assert_ne!`, the
/// `debug_` forms and their `core::`/`std::` paths. `text` may span lines:
/// [`inline_const_assertion_lines`] passes a rustfmt-split block as is.
/// Read on masked text, so a quoted `}` cannot end it. A const block
/// producing a value (`let x = const { 1 + 2 };`) is runtime-visible and is
/// not matched.
fn is_inline_const_assertion(text: &str, masked: &str) -> bool {
    let Some(rest) = masked.trim().strip_prefix("const") else {
        return false;
    };
    let Some(body) = rest.trim_start().strip_prefix('{') else {
        return false;
    };
    let tail = body.trim_end();
    let tail = tail.strip_suffix(';').map_or(tail, str::trim_end);
    let Some(inner) = tail.strip_suffix('}') else {
        return false;
    };
    let inner = inner.trim();
    let inner = inner.strip_suffix(';').map_or(inner, str::trim_end);
    let inner = ["::core::", "::std::", "core::", "std::"]
        .iter()
        .find_map(|path| inner.strip_prefix(path))
        .map_or(inner, str::trim_start);
    // Masked text has comments as spaces, so `assert /* note */ !(..)` reads
    // as `assert   !(..)`: whitespace may sit between the name and `!`.
    let name_end = inner
        .find(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .unwrap_or(inner.len());
    if !matches!(
        &inner[..name_end],
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
    ) {
        return false;
    }
    let Some(call) = inner[name_end..].trim_start().strip_prefix('!') else {
        return false;
    };
    let call = call.trim_start();
    // One macro call spanning the whole block, in any delimiter (`assert!(..)`,
    // `assert![..]`, `assert!{..}`): its opening delimiter closes at the
    // block's end, so `assert!(a); f()` is not a lone assertion.
    let Some(args) = call
        .strip_prefix('(')
        .or_else(|| call.strip_prefix('['))
        .or_else(|| call.strip_prefix('{'))
    else {
        return false;
    };
    let mut depth = 1usize;
    let mut args_len = None;
    for (at, byte) in args.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    args_len = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(args_len) = args_len.filter(|len| len + 1 == args.len()) else {
        return false;
    };
    // Masking blanks literals, so `assert!(a); "small"` would read as a lone
    // assertion. Every string or char literal must sit inside the macro's
    // arguments. The mask keeps byte offsets, so `text` and `masked` align.
    let args_start = args.as_ptr() as usize - masked.as_ptr() as usize;
    let args_end = args_start + args_len;
    let inside = |open: usize, close: usize| args_start <= open && close < args_end;
    let (_, char_literals) = crate::analysis::extract::mask_with_char_literals(text);
    crate::analysis::extract::string_literal_spans(text)
        .into_iter()
        .all(|(open, close, _)| inside(open, close))
        && char_literals
            .into_iter()
            .all(|(open, close)| inside(open, close))
}

#[cfg(test)]
mod tests;
