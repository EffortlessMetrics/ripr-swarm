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
    let mut payloads = constructor_open_indices(text)
        .into_iter()
        .filter_map(|open| {
            let path = constructor_path_before_open(text, open)?;
            let arguments = delimited_contents_at(text, open)?;
            Some(ErrorConstructorPayload {
                path,
                string_literals: string_literals(&arguments),
            })
        })
        .collect::<Vec<_>>();
    payloads.sort();
    payloads.dedup();
    payloads
}

pub(in crate::analysis) fn error_result_payload_literal_sets(text: &str) -> Vec<Vec<String>> {
    let mut payloads = result_error_open_indices(text)
        .into_iter()
        .filter_map(|open| {
            let arguments = delimited_contents_at(text, open)?;
            let literals = string_literals(&arguments);
            (!literals.is_empty()).then_some(literals)
        })
        .collect::<Vec<_>>();
    payloads.sort();
    payloads.dedup();
    payloads
}

/// Numeric payloads inside `Err(..)` on assertion or owner text (`404`, `9u8`).
pub(in crate::analysis) fn error_result_payload_numeric_literals(text: &str) -> Vec<String> {
    let mut payloads = result_error_open_indices(text)
        .into_iter()
        .filter_map(|open| {
            let arguments = delimited_contents_at(text, open)?;
            numeric_err_payload_literal(arguments.trim())
        })
        .collect::<Vec<_>>();
    payloads.sort();
    payloads.dedup();
    payloads
}

fn numeric_err_payload_literal(arguments: &str) -> Option<String> {
    if arguments.is_empty() {
        return None;
    }
    let mut token = arguments;
    let negative = token.starts_with('-');
    if negative {
        token = token.trim_start_matches('-');
    }
    let compact: String = token.chars().filter(|ch| !ch.is_whitespace()).collect();
    if compact.is_empty() || compact.contains("::") || compact.contains('(') {
        return None;
    }
    if !numeric_literal_token(&compact) {
        return None;
    }
    Some(if negative {
        format!("-{compact}")
    } else {
        compact
    })
}

fn numeric_literal_token(text: &str) -> bool {
    let (int, rest) = text.split_at(
        text.find(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
            .unwrap_or(text.len()),
    );
    if int.is_empty() || !int.starts_with(|ch: char| ch.is_ascii_digit()) {
        return false;
    }
    let suffix = match rest.strip_prefix('.') {
        Some(fraction) => {
            let digits = fraction
                .find(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
                .unwrap_or(fraction.len());
            if digits == 0 {
                return false;
            }
            &fraction[digits..]
        }
        None => rest,
    };
    suffix.is_empty()
        || matches!(
            suffix,
            "u8" | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "f32"
                | "f64"
        )
}

pub(in crate::analysis) fn rust_string_literals(text: &str) -> Vec<String> {
    string_literals(text)
}

fn constructor_open_indices(text: &str) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if in_line_comment {
            if ch == '\n' {
                in_line_comment = false;
            }
            continue;
        }
        if in_block_comment {
            if ch == '*'
                && let Some((_, '/')) = chars.peek().copied()
            {
                let _ = chars.next();
                in_block_comment = false;
            }
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '/' => match chars.peek().copied() {
                Some((_, '/')) => {
                    let _ = chars.next();
                    in_line_comment = true;
                }
                Some((_, '*')) => {
                    let _ = chars.next();
                    in_block_comment = true;
                }
                _ => {}
            },
            '(' => indices.push(index),
            _ => {}
        }
    }
    indices
}

fn result_error_open_indices(text: &str) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if in_line_comment {
            if ch == '\n' {
                in_line_comment = false;
            }
            continue;
        }
        if in_block_comment {
            if ch == '*'
                && let Some((_, '/')) = chars.peek().copied()
            {
                let _ = chars.next();
                in_block_comment = false;
            }
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '/' => match chars.peek().copied() {
                Some((_, '/')) => {
                    let _ = chars.next();
                    in_line_comment = true;
                }
                Some((_, '*')) => {
                    let _ = chars.next();
                    in_block_comment = true;
                }
                _ => {}
            },
            'E' if text[index..].starts_with("Err(") && token_boundary_before(text, index) => {
                indices.push(index + "Err".len());
            }
            _ => {}
        }
    }
    indices
}

fn token_boundary_before(text: &str, index: usize) -> bool {
    index == 0
        || !text[..index]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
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

fn delimited_contents_at(text: &str, open: usize) -> Option<String> {
    if text.as_bytes().get(open).copied()? != b'(' {
        return None;
    }
    let mut depth = 0i32;
    let mut content_start = None;
    let mut in_string = false;
    let mut escaped = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut chars = text[open..].char_indices().peekable();
    while let Some((offset, ch)) = chars.next() {
        let index = open + offset;
        if in_line_comment {
            if ch == '\n' {
                in_line_comment = false;
            }
            continue;
        }
        if in_block_comment {
            if ch == '*'
                && let Some((_, '/')) = chars.peek().copied()
            {
                let _ = chars.next();
                in_block_comment = false;
            }
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '/' => match chars.peek().copied() {
                Some((_, '/')) => {
                    let _ = chars.next();
                    in_line_comment = true;
                }
                Some((_, '*')) => {
                    let _ = chars.next();
                    in_block_comment = true;
                }
                _ => {}
            },
            '(' => {
                depth += 1;
                if depth == 1 {
                    content_start = Some(index + ch.len_utf8());
                }
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let start = content_start?;
                    return Some(text[start..index].to_string());
                }
            }
            _ => {}
        }
    }
    None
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
    ch.is_ascii_alphanumeric() || ch == '_' || ch == ':'
}

fn string_literals(text: &str) -> Vec<String> {
    let mut literals = Vec::new();
    let mut start = None;
    let mut escaped = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if in_line_comment {
            if ch == '\n' {
                in_line_comment = false;
            }
            continue;
        }
        if in_block_comment {
            if ch == '*'
                && let Some((_, '/')) = chars.peek().copied()
            {
                let _ = chars.next();
                in_block_comment = false;
            }
            continue;
        }
        if let Some(content_start) = start {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                let literal = text[content_start..index].to_string();
                if !literal.is_empty() {
                    literals.push(literal);
                }
                start = None;
            }
            continue;
        }
        match ch {
            '"' => start = Some(index + ch.len_utf8()),
            '/' => match chars.peek().copied() {
                Some((_, '/')) => {
                    let _ = chars.next();
                    in_line_comment = true;
                }
                Some((_, '*')) => {
                    let _ = chars.next();
                    in_block_comment = true;
                }
                _ => {}
            },
            _ => {}
        }
    }
    literals.sort();
    literals.dedup();
    literals
}

#[cfg(test)]
mod tests;
