//! Recognizes a file-level mock binding for RIPR-SPEC-0247 rule 7: `const mock =
//! vi.fn()` and mocks created through `vi.hoisted`.

use super::super::super::classifier::ts_mask_literals_and_comments_division_only;
use super::super::{identifier_offsets, is_identifier_part, is_identifier_start};
use std::path::Path;

/// Whether `mock` is bound once as a fresh `vi.fn()` / `jest.fn()`, including
/// inside an immediate `vi.hoisted` initializer.
pub(super) fn is_file_mock_binding(_file: &Path, source: &str, mock: &str) -> bool {
    if !is_name(mock) {
        return false;
    }
    let masked = ts_mask_literals_and_comments_division_only(source);
    identifier_offsets(&masked, mock)
        .into_iter()
        .any(|at| binding_site_is_mock(&masked, at, mock))
}

fn binding_site_is_mock(masked: &str, at: usize, mock: &str) -> bool {
    let Some((decl, start)) = const_declarator(masked, at) else {
        return false;
    };
    if !at_in_binding_region(decl, start, at) {
        return false;
    }
    let Some(init) = initializer_of(decl) else {
        return false;
    };
    if direct_mock_factory(init) {
        return simple_const_binding(decl, mock);
    }
    let Some(hoisted_body) = hoisted_callback_body(init) else {
        return false;
    };
    if direct_mock_factory(hoisted_body) {
        return simple_const_binding(decl, mock);
    }
    let Some(binding) = decl.strip_prefix("const").map(|rest| rest.trim_start()) else {
        return false;
    };
    let Some(pattern_part) = binding.split('=').next() else {
        return false;
    };
    let pattern_part = pattern_part.trim();
    if !pattern_part.starts_with('{') {
        return false;
    }
    let Some(inner) = braced_inner(pattern_part) else {
        return false;
    };
    let pattern = format!("{{{inner}}}");
    if !pattern_binds_name(&pattern, mock) {
        return false;
    }
    let Some(property) = destructured_property_for_mock(&pattern, mock) else {
        return false;
    };
    if !object_pattern_binds_mock_key_once(&pattern, property) {
        return false;
    }
    hoisted_object_mock_is_exclusive(hoisted_body, property)
}

fn at_in_binding_region(decl: &str, decl_start: usize, at: usize) -> bool {
    let binding = match decl.strip_prefix("const") {
        Some(rest) => rest.trim_start(),
        None => return false,
    };
    let eq = match top_level_char(binding, '=') {
        Some(index) => index,
        None => return false,
    };
    at < decl_start + decl.len() - binding.len() + eq
}

fn const_declarator(masked: &str, at: usize) -> Option<(&str, usize)> {
    let start = masked[..=at].rfind("const ")?;
    let end = const_declarator_end(masked, start)?;
    if at >= end {
        return None;
    }
    Some((&masked[start..end], start))
}

fn const_declarator_end(masked: &str, start: usize) -> Option<usize> {
    let mut depth_paren = 0u32;
    let mut depth_brace = 0u32;
    let mut depth_bracket = 0u32;
    for (index, ch) in masked[start..].char_indices() {
        let abs = start + index;
        match ch {
            '(' => depth_paren += 1,
            ')' if depth_paren > 0 => depth_paren -= 1,
            '{' => depth_brace += 1,
            '}' if depth_brace > 0 => depth_brace -= 1,
            '[' => depth_bracket += 1,
            ']' if depth_bracket > 0 => depth_bracket -= 1,
            ';' if depth_paren == 0 && depth_brace == 0 && depth_bracket == 0 && abs > start => {
                return Some(abs);
            }
            '\n' if depth_paren == 0 && depth_brace == 0 && depth_bracket == 0 && abs > start => {
                let before = masked[start..abs].trim_end();
                let after = masked[abs + 1..].trim_start();
                let continues = before.ends_with('=')
                    || before.ends_with(',')
                    || matches!(after.chars().next(), Some('.' | '?' | '('));
                if !continues {
                    return Some(abs);
                }
            }
            _ => {}
        }
    }
    if depth_paren == 0 && depth_brace == 0 && depth_bracket == 0 {
        return Some(masked.len());
    }
    None
}

fn initializer_of(decl: &str) -> Option<&str> {
    let binding = decl.strip_prefix("const")?.trim_start();
    let eq = top_level_char(binding, '=')?;
    Some(binding[eq + 1..].trim_start())
}

fn simple_const_binding(decl: &str, mock: &str) -> bool {
    let Some(binding) = decl.strip_prefix("const").map(|rest| rest.trim_start()) else {
        return false;
    };
    binding
        .strip_prefix(mock)
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

fn pattern_binds_name(pattern: &str, mock: &str) -> bool {
    let Some(inner) = pattern
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .map(str::trim)
    else {
        return false;
    };
    inner.split(',').any(|part| {
        let part = part.trim();
        part == mock
            || part
                .strip_prefix(mock)
                .is_some_and(|rest| rest.trim_start().starts_with(':'))
            || part
                .split_once(':')
                .is_some_and(|(_, alias)| alias.trim() == mock)
    })
}

fn destructured_property_for_mock<'a>(pattern: &'a str, mock: &str) -> Option<&'a str> {
    let inner = pattern.strip_prefix('{')?.strip_suffix('}')?.trim();
    for part in inner.split(',') {
        let part = part.trim();
        if part == mock {
            return Some(part);
        }
        if let Some((property, alias)) = part.split_once(':')
            && alias.trim() == mock
        {
            return Some(property.trim());
        }
    }
    None
}

fn hoisted_object_mock_is_exclusive(hoisted_body: &str, property: &str) -> bool {
    let Some(inner) = hoisted_object_literal_inner(hoisted_body) else {
        return false;
    };
    let entries: Vec<_> = top_level_commas(inner)
        .into_iter()
        .filter(|entry| !entry.trim().is_empty())
        .collect();
    if entries.len() != 1 {
        return false;
    }
    let entry = entries[0].trim();
    if entry.starts_with("...") || entry.starts_with('[') || entry.contains("get ") {
        return false;
    }
    let Some((key, value)) = static_object_entry(entry) else {
        return false;
    };
    key == property && direct_mock_factory(value)
}

fn hoisted_object_literal_inner(hoisted_body: &str) -> Option<&str> {
    let mut body = hoisted_body.trim();
    while body.starts_with('(') {
        let close = paren_group_end(body)?;
        body = body[1..close].trim();
    }
    braced_inner(body)
}

fn braced_inner(text: &str) -> Option<&str> {
    let open = text.find('{')?;
    let mut depth = 0u32;
    for (index, ch) in text[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    let end = open + index;
                    return Some(text[open + 1..end].trim());
                }
            }
            _ => {}
        }
    }
    None
}

fn hoisted_callback_body(init: &str) -> Option<&str> {
    let tail = init
        .strip_prefix("vi.hoisted")
        .or_else(|| init.strip_prefix("jest.hoisted"))?
        .trim_start();
    let close = paren_group_end(tail)?;
    let inside = tail[1..close].trim();
    let body = inside
        .strip_prefix("() =>")
        .or_else(|| inside.strip_prefix("function()"))
        .or_else(|| inside.strip_prefix("function ()"))?
        .trim();
    if body.starts_with('{') {
        let inner = braced_inner(body)?;
        let statement = inner.trim();
        let value = statement.strip_prefix("return")?;
        Some(value.trim())
    } else if top_level_statement_break(body) {
        None
    } else {
        Some(body)
    }
}

fn direct_mock_factory(text: &str) -> bool {
    let text = text.trim();
    for factory in ["vi.fn", "jest.fn"] {
        let Some(rest) = text.strip_prefix(factory) else {
            continue;
        };
        if !(rest.starts_with('(') || rest.starts_with('<')) {
            continue;
        }
        let Some(consumed) = mock_factory_call_suffix(rest) else {
            continue;
        };
        if rest[consumed..].trim().is_empty() {
            return true;
        }
    }
    false
}

fn mock_factory_call_suffix(rest: &str) -> Option<usize> {
    let mut index = 0usize;
    if rest.starts_with('<') {
        index = generic_angle_group_end(rest)? + 1;
    }
    if rest[index..].starts_with('(') {
        let close = paren_group_end(&rest[index..])?;
        return Some(index + close + 1);
    }
    None
}

fn generic_angle_group_end(text: &str) -> Option<usize> {
    if !text.starts_with('<') {
        return None;
    }
    let mut depth = 0u32;
    for (index, ch) in text.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => {
                let arrow_close = text[..index].ends_with('=');
                if arrow_close {
                    continue;
                }
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn static_object_entry(entry: &str) -> Option<(&str, &str)> {
    if entry.starts_with("...") || entry.starts_with('[') {
        return None;
    }
    let (key, value) = entry.split_once(':')?;
    Some((key.trim(), value.trim()))
}

fn object_pattern_binds_mock_key_once(pattern: &str, key: &str) -> bool {
    let Some(inner) = pattern
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .map(str::trim)
    else {
        return false;
    };
    let parts: Vec<_> = inner
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() != 1 {
        return false;
    }
    binding_part_targets_key(parts[0], key)
}

fn binding_part_targets_key(part: &str, key: &str) -> bool {
    if part.contains('\'') || part.contains('"') {
        return false;
    }
    if part == key {
        return true;
    }
    part.split_once(':')
        .is_some_and(|(property, _)| property.trim() == key)
}

fn top_level_statement_break(text: &str) -> bool {
    let mut depth_paren = 0u32;
    let mut depth_brace = 0u32;
    let mut depth_bracket = 0u32;
    for ch in text.chars() {
        match ch {
            '(' => depth_paren += 1,
            ')' if depth_paren > 0 => depth_paren -= 1,
            '{' => depth_brace += 1,
            '}' if depth_brace > 0 => depth_brace -= 1,
            '[' => depth_bracket += 1,
            ']' if depth_bracket > 0 => depth_bracket -= 1,
            ';' if depth_paren == 0 && depth_brace == 0 && depth_bracket == 0 => return true,
            _ => {}
        }
    }
    false
}

fn top_level_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth_paren = 0u32;
    let mut depth_brace = 0u32;
    let mut depth_bracket = 0u32;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth_paren += 1,
            ')' if depth_paren > 0 => depth_paren -= 1,
            '{' => depth_brace += 1,
            '}' if depth_brace > 0 => depth_brace -= 1,
            '[' => depth_bracket += 1,
            ']' if depth_bracket > 0 => depth_bracket -= 1,
            ',' if depth_paren == 0 && depth_brace == 0 && depth_bracket == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts
}

fn top_level_char(text: &str, ch: char) -> Option<usize> {
    let mut depth_paren = 0u32;
    let mut depth_brace = 0u32;
    let mut depth_bracket = 0u32;
    for (index, c) in text.char_indices() {
        match c {
            '(' => depth_paren += 1,
            ')' if depth_paren > 0 => depth_paren -= 1,
            '{' => depth_brace += 1,
            '}' if depth_brace > 0 => depth_brace -= 1,
            '[' => depth_bracket += 1,
            ']' if depth_bracket > 0 => depth_bracket -= 1,
            _ if c == ch && depth_paren == 0 && depth_brace == 0 && depth_bracket == 0 => {
                return Some(index);
            }
            _ => {}
        }
    }
    None
}

/// Index of the `)` that closes a leading `(`…`)` group.
fn paren_group_end(text: &str) -> Option<usize> {
    if !text.starts_with('(') {
        return None;
    }
    let mut depth = 0u32;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_name(text: &str) -> bool {
    text.starts_with(is_identifier_start) && text.chars().all(is_identifier_part)
}

#[cfg(test)]
mod tests;
