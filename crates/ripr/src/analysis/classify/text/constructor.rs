use crate::analysis::extract::{delimited_range, mask_comments_and_strings, string_literal_spans};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::analysis) struct ErrorConstructorPayload {
    pub(in crate::analysis) path: String,
    pub(in crate::analysis) string_literals: Vec<String>,
}

pub(in crate::analysis) fn error_constructor_call_paths(text: &str) -> Vec<String> {
    let mut paths = error_constructor_payloads(text)
        .into_iter()
        .map(|payload| payload.path)
        .collect::<Vec<_>>();
    paths.sort();
    paths.dedup();
    paths
}

pub(in crate::analysis) fn error_constructor_payloads(text: &str) -> Vec<ErrorConstructorPayload> {
    let masked = mask_comments_and_strings(text);
    let mut payloads = masked
        .match_indices('(')
        .filter_map(|(open, _)| {
            let path = constructor_path_before_open(text, open)?;
            let arguments = delimited_range(&masked, open)?;
            Some(ErrorConstructorPayload {
                path,
                string_literals: rust_string_literals(&text[arguments]),
            })
        })
        .collect::<Vec<_>>();
    payloads.sort();
    payloads.dedup();
    payloads
}

pub(in crate::analysis) fn error_result_payload_literal_sets(text: &str) -> Vec<Vec<String>> {
    let masked = mask_comments_and_strings(text);
    let mut payloads = masked
        .match_indices("Err(")
        .filter(|(start, _)| token_boundary_before(&masked, *start))
        .filter_map(|(start, _)| {
            let arguments = delimited_range(&masked, start + "Err".len())?;
            let literals = rust_string_literals(&text[arguments]);
            (!literals.is_empty()).then_some(literals)
        })
        .collect::<Vec<_>>();
    payloads.sort();
    payloads.dedup();
    payloads
}

pub(in crate::analysis) fn rust_string_literals(text: &str) -> Vec<String> {
    let mut literals = string_literal_spans(text)
        .into_iter()
        .map(|(open, close, _)| &text[open + 1..close])
        .filter(|literal| !literal.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    literals.sort();
    literals.dedup();
    literals
}

fn token_boundary_before(text: &str, index: usize) -> bool {
    index == 0
        || !text[..index]
            .chars()
            .next_back()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

fn constructor_path_before_open(text: &str, open: usize) -> Option<String> {
    let before = text.get(..open)?;
    let start = before
        .char_indices()
        .rev()
        .find_map(|(index, ch)| (!is_rust_path_char(ch)).then_some(index + ch.len_utf8()))
        .unwrap_or(0);
    let path = before[start..].trim();
    is_error_constructor_path(path).then(|| path.to_string())
}

fn is_error_constructor_path(path: &str) -> bool {
    let Some((owner, method)) = path.rsplit_once("::") else {
        return false;
    };
    let Some(owner_tail) = owner.rsplit("::").next() else {
        return false;
    };
    let owner_is_type = owner_tail
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_uppercase());
    // #3232: the final segment may start with any ASCII alphabetic character.
    // Lowercase covers method-shaped constructors (`Type::new`, `Error::other`);
    // uppercase covers tuple-like enum variants (`MyError::Io(..)`) — the
    // idiomatic constructor family the lowercase-only rule excluded. The gate
    // is only reached for paths immediately followed by a call `(`, so
    // non-call associated items (bare consts like `Type::RED`) are excluded
    // structurally, and brace-initialised struct variants
    // (`MyError::InvalidState { .. }`) are outside this extractor's syntax
    // boundary by the same call-paren prerequisite.
    let method_is_constructor = method.starts_with(|ch: char| ch.is_ascii_alphabetic());
    owner_is_type && method_is_constructor
}

fn is_rust_path_char(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':'
}

#[cfg(test)]
mod tests;
