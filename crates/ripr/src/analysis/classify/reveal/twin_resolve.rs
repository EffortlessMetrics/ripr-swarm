//! #19657: resolve which callee or local body a twin comparison actually runs
//! when imports, shadowing locals, or static branches hide the owner-running
//! crate helper.

use super::super::activation;
use super::{
    flattened_use_paths, mask_comments_and_strings, twin_ident, twin_numeric_literal,
    twin_path_step, twin_statement, twin_tokens,
};

/// Lookup key for [`super::TwinIndependence::bodies`]: a bare `make_bag` call
/// bound by `use crate::other::make_bag` becomes `other::make_bag`; an
/// ambiguous or workspace-root import keeps the bare name.
pub(super) fn twin_callee_lookup_key(test_body: &str, callee: &str) -> String {
    twin_callee_lookup_key_at(test_body, callee, usize::MAX, true)
}

/// Import-aware callee key at a call site. When `apply_import` is false (a
/// nested call inside an already-resolved helper body), only the bare name is
/// used so a test `use mk2 as make_bag` cannot make an inner `make_bag` call
/// recurse to `mk2` and read as owner-free.
pub(super) fn twin_callee_lookup_key_at(
    test_body: &str,
    callee: &str,
    call_at: usize,
    apply_import: bool,
) -> String {
    if !apply_import {
        return callee.to_string();
    }
    twin_imported_callee_key_at(test_body, callee, call_at).unwrap_or_else(|| callee.to_string())
}

/// A literal or a simple `N + M` numeric sum, the only rewrite right-hand
/// sides treated as owner-independent without deeper analysis.
pub(super) fn twin_static_numeric_expr(text: &str) -> bool {
    let text = text.trim();
    if twin_numeric_literal(text) {
        return true;
    }
    let mut parts = text.split('+').map(str::trim);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(left), Some(right), None) => {
            twin_numeric_literal(left) && twin_numeric_literal(right)
        }
        _ => false,
    }
}

/// When exactly one `use` in `test_body` binds `callee` to module-qualified
/// path, the key without a `crate::`/`super::` prefix (`other::make_bag`).
pub(super) fn twin_imported_callee_key(test_body: &str, callee: &str) -> Option<String> {
    twin_imported_callee_key_at(test_body, callee, usize::MAX)
}

/// Import key for a call at `call_at`: the `use` must be the sole binding of
/// `callee`, sit at the test fn's top level, and be in scope at the call (a
/// `use` inside a nested block does not rename a call outside it).
pub(super) fn twin_imported_callee_key_at(
    test_body: &str,
    callee: &str,
    call_at: usize,
) -> Option<String> {
    if !twin_sole_binding_of_name(test_body, callee) {
        return None;
    }
    let mut resolved = Vec::new();
    for (import_at, import) in flattened_use_paths_with_offsets(test_body) {
        if !twin_at_fn_body_top_level(test_body, import_at) {
            continue;
        }
        if call_at != usize::MAX && !twin_import_visible_at(test_body, import_at, call_at) {
            continue;
        }
        if import.path.ends_with("::*") {
            continue;
        }
        let terminal = import
            .path
            .rsplit("::")
            .next()
            .unwrap_or(import.path.as_str());
        let bound = import.alias.as_deref().unwrap_or(terminal);
        if bound != callee {
            continue;
        }
        let mut path = import.path.as_str();
        path = path.strip_prefix("crate::").unwrap_or(path);
        path = path.strip_prefix("self::").unwrap_or(path);
        path = path.strip_prefix("super::").unwrap_or(path);
        if path == callee {
            continue;
        }
        resolved.push(path.to_string());
    }
    match resolved.len() {
        1 => Some(resolved.pop().unwrap_or_default()),
        _ => None,
    }
}

fn flattened_use_paths_with_offsets(source: &str) -> Vec<(usize, super::UsePath)> {
    super::use_statement_spans(source)
        .into_iter()
        .flat_map(|(at, statement)| {
            let mut paths = Vec::new();
            if let Some(rest) = statement.trim_start().strip_prefix("use") {
                super::flatten_use_items("", rest, &mut paths);
            }
            paths.into_iter().map(move |path| (at, path))
        })
        .collect()
}

/// Whether `name` is bound exactly once in `test_body` (`let`, nested `fn`,
/// or a `use` alias / terminal import).
pub(super) fn twin_sole_binding_of_name(test_body: &str, name: &str) -> bool {
    twin_binding_decl_count(test_body, name) == 1
}

pub(super) fn twin_binding_decl_count(test_body: &str, name: &str) -> usize {
    let masked = mask_comments_and_strings(test_body);
    let mut count = 0usize;
    for (let_at, rest) in super::twin_let_patterns(&masked) {
        let _ = let_at;
        let pattern = rest.split(['=', ';']).next().unwrap_or_default();
        if super::twin_tokens(pattern)
            .into_iter()
            .any(|(start, end)| &pattern[start..end] == name)
        {
            count += 1;
        }
    }
    count += twin_nested_fn_decl_count(test_body, name);
    for (_, import) in flattened_use_paths_with_offsets(test_body) {
        if import.path.ends_with("::*") {
            continue;
        }
        let terminal = import
            .path
            .rsplit("::")
            .next()
            .unwrap_or(import.path.as_str());
        let bound = import.alias.as_deref().unwrap_or(terminal);
        if bound == name {
            count += 1;
        }
    }
    count
}

fn twin_fn_body_brace_open(test_body: &str) -> Option<usize> {
    let masked = mask_comments_and_strings(test_body);
    masked.find('{')
}

pub(super) fn twin_at_fn_body_top_level(test_body: &str, at: usize) -> bool {
    let Some(fn_open) = twin_fn_body_brace_open(test_body) else {
        return false;
    };
    let masked = mask_comments_and_strings(test_body);
    twin_enclosing_block_open(&masked, at) == fn_open
}

fn twin_enclosing_block_open(masked: &str, at: usize) -> usize {
    let end = at.min(masked.len().saturating_sub(1));
    masked[..=end]
        .char_indices()
        .filter(|&(_, ch)| ch == '{')
        .map(|(open, _)| open)
        .last()
        .unwrap_or(0)
}

pub(super) fn twin_import_visible_at(test_body: &str, import_at: usize, call_at: usize) -> bool {
    if call_at == usize::MAX {
        return true;
    }
    if call_at <= import_at {
        return false;
    }
    let masked = mask_comments_and_strings(test_body);
    let block_open = twin_enclosing_block_open(&masked, import_at);
    let Some(block_close) = matching_brace(&masked, block_open) else {
        return false;
    };
    call_at < block_close
}

fn twin_nested_fn_decl_count(test_body: &str, name: &str) -> usize {
    let masked = mask_comments_and_strings(test_body);
    twin_tokens(&masked)
        .into_iter()
        .filter(|&(from, to)| {
            &masked[from..to] == name
                && masked[..from]
                    .trim_end()
                    .rsplit(|ch: char| !twin_ident(ch))
                    .next()
                    == Some("fn")
                && !twin_path_step(masked[..from].trim_end())
        })
        .take(2)
        .count()
}

/// A nested `fn name(..) { .. }` in the test body, when present.
pub(super) fn twin_local_fn_body(test_body: &str, name: &str) -> Option<String> {
    twin_local_fn_body_at(test_body, name, usize::MAX)
}

pub(super) fn twin_local_fn_body_at(test_body: &str, name: &str, call_at: usize) -> Option<String> {
    if !twin_sole_binding_of_name(test_body, name) {
        return None;
    }
    let masked = mask_comments_and_strings(test_body);
    for (from, to) in twin_tokens(&masked) {
        let word = &masked[from..to];
        if word != name {
            continue;
        }
        let before = masked[..from].trim_end();
        if before
            .rsplit(|ch: char| !twin_ident(ch))
            .next()
            .is_some_and(|prev| prev == "fn")
            && !twin_path_step(before)
        {
            if call_at != usize::MAX {
                if from >= call_at || !twin_at_fn_body_top_level(test_body, from) {
                    continue;
                }
            }
            let after_start = skip_ascii_whitespace(&masked, to);
            if masked.get(after_start..)?.starts_with('(') {
                let open = find_byte(&masked, b'{', after_start)?;
                let close = matching_brace(&masked, open)?;
                let raw = twin_unmasked_range(test_body, open + 1, close);
                return Some(mask_comments_and_strings(&raw));
            }
        }
    }
    None
}

/// Right-hand side of `let name = |params| expr` or `let name = |params| { .. }`.
pub(super) fn twin_local_closure_rhs(test_body: &str, name: &str) -> Option<String> {
    twin_local_closure_rhs_at(test_body, name, usize::MAX)
}

/// Closure shadow active at `call_at`: sole top-level `let name = |..|` that
/// is declared strictly before the call.
pub(super) fn twin_local_closure_rhs_at(
    test_body: &str,
    name: &str,
    call_at: usize,
) -> Option<String> {
    if !twin_sole_binding_of_name(test_body, name) {
        return None;
    }
    let masked = mask_comments_and_strings(test_body);
    for (let_at, _) in super::twin_let_patterns(&masked) {
        let rest_base = skip_ascii_whitespace(&masked, let_at + "let".len());
        let (name_start, binding) = strip_leading_mut_binding(&masked, rest_base)?;
        if binding
            .strip_prefix(name)
            .filter(|tail| !tail.chars().next().is_some_and(twin_ident))
            .is_none()
        {
            continue;
        }
        let after_name = name_start + name.len();
        let eq_rel = masked.get(after_name..)?.find('=')?;
        let rhs_start = skip_ascii_whitespace(&masked, after_name + eq_rel + 1);
        let stmt_len = twin_statement(&masked[rhs_start..]).len();
        let stmt_abs_end = rhs_start + stmt_len;
        let raw_stmt = &masked[rhs_start..stmt_abs_end];
        let stmt_trim = rhs_start + (raw_stmt.len() - raw_stmt.trim_start().len());
        let stmt = raw_stmt.trim_start();
        if !stmt.starts_with('|') {
            continue;
        }
        if call_at != usize::MAX {
            if let_at >= call_at || !twin_at_fn_body_top_level(test_body, let_at) {
                continue;
            }
        }
        let first_pipe = stmt.find('|')?;
        let second_rel = stmt[first_pipe + 1..].find('|')?;
        let body_start =
            skip_ascii_whitespace(&masked, stmt_trim + first_pipe + 1 + second_rel + 1);
        let (body_start, body_end) = if masked.get(body_start..)?.starts_with('{') {
            let close = matching_brace(&masked, body_start)?;
            (body_start + 1, close)
        } else {
            let body_len = twin_statement(&masked[body_start..]).len();
            (body_start, body_start + body_len)
        };
        let extracted = twin_unmasked_range(test_body, body_start, body_end);
        return Some(extracted.trim().to_string());
    }
    None
}

/// When `body` is a single-parameter function and `args[0]` is a numeric
/// literal, narrow to the `else` arm of a tail `if param > N` when the literal
/// cannot take the then-branch. Keeps prefix/suffix statements so owner calls
/// outside the if/else are not dropped; refuses when the if/else is not the
/// body's tail expression or `else` is not brace-matched to the then-block.
pub(super) fn twin_body_for_literal_args(body: &str, args: &[String]) -> String {
    let first_arg = args.first().map(|arg| arg.trim());
    let Some(first_arg) = first_arg else {
        return body.to_string();
    };
    let Some(arg_value) = twin_i64_from_numeric_literal(first_arg) else {
        return body.to_string();
    };
    let Some(param) = twin_fn_first_param(body) else {
        return body.to_string();
    };
    let masked = mask_comments_and_strings(body);
    let if_arm = format!("if {param} >");
    let Some(if_at) = masked.find(&if_arm) else {
        return body.to_string();
    };
    let lit_start = skip_ascii_whitespace(&masked, if_at + if_arm.len());
    let lit_end = lit_start
        + masked[lit_start..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(masked.len() - lit_start);
    let Some(threshold) = twin_i64_from_numeric_literal(&masked[lit_start..lit_end]) else {
        return body.to_string();
    };
    if arg_value > threshold {
        return body.to_string();
    }
    let then_open = skip_ascii_whitespace(&masked, lit_end);
    if masked.as_bytes().get(then_open) != Some(&b'{') {
        return body.to_string();
    }
    let Some(then_close) = matching_brace(&masked, then_open) else {
        return body.to_string();
    };
    let else_at = skip_ascii_whitespace(&masked, then_close + 1);
    if !masked[else_at..].starts_with("else") {
        return body.to_string();
    }
    let after_else_keyword = else_at + "else".len();
    if masked
        .as_bytes()
        .get(after_else_keyword)
        .is_some_and(|next| next.is_ascii_alphanumeric() || *next == b'_')
    {
        return body.to_string();
    }
    let after_else_start = skip_ascii_whitespace(&masked, after_else_keyword);
    let (start, end, resume) = if masked.as_bytes().get(after_else_start) == Some(&b'{') {
        let Some(close) = matching_brace(&masked, after_else_start) else {
            return body.to_string();
        };
        (after_else_start + 1, close, close + 1)
    } else {
        let stmt_len = twin_statement(&masked[after_else_start..]).len();
        let end = after_else_start + stmt_len;
        (after_else_start, end, end)
    };
    let tail = masked[resume..].trim();
    if !(tail.is_empty() || tail == "}") {
        return body.to_string();
    }
    let (Some(prefix), Some(suffix)) = (body.get(..if_at), body.get(resume..)) else {
        return body.to_string();
    };
    let arm = twin_unmasked_range(body, start, end);
    format!("{prefix}{arm}{suffix}")
}

fn twin_fn_first_param(body: &str) -> Option<String> {
    let open = body.find('(')?;
    // Bodies without a signature (local fn extraction) may contain unrelated
    // call parentheses; only trust a real `fn` parameter list.
    let prefix = &body[..open];
    if prefix.contains('{') || prefix.contains(';') || prefix.contains('=') {
        return None;
    }
    let has_fn_keyword = prefix
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|token| token == "fn");
    if !has_fn_keyword {
        return None;
    }
    let close = body[open + 1..].find(')')? + open + 1;
    let params = body[open + 1..close].trim();
    let name = params
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .split(':')
        .next()
        .unwrap_or_default()
        .trim();
    if name.is_empty() || name == "mut" || name == "ref" || name.contains("self") {
        return None;
    }
    Some(name.to_string())
}

/// Whole-token integer parse for literals accepted by [`twin_numeric_literal`].
fn twin_i64_from_numeric_literal(text: &str) -> Option<i64> {
    let text = text.trim();
    if !twin_numeric_literal(text) {
        return None;
    }
    let int_end = text
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
        .unwrap_or(text.len());
    let digits: String = text[..int_end].chars().filter(|&ch| ch != '_').collect();
    digits.parse().ok()
}

/// [`mask_comments_and_strings`] preserves byte length; copy the matching range
/// from the unmasked source.
fn twin_unmasked_range(source: &str, start: usize, end: usize) -> String {
    source.get(start..end).unwrap_or("").to_string()
}

fn skip_ascii_whitespace(text: &str, mut index: usize) -> usize {
    while let Some(rest) = text.get(index..) {
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch.is_ascii_whitespace() {
            index += ch.len_utf8();
        } else {
            break;
        }
    }
    index
}

fn find_byte(text: &str, needle: u8, from: usize) -> Option<usize> {
    text.as_bytes()
        .get(from..)?
        .iter()
        .position(|byte| *byte == needle)
        .map(|rel| from + rel)
}

fn strip_leading_mut_binding(masked: &str, base: usize) -> Option<(usize, &str)> {
    let rest = masked.get(base..)?;
    let leading = rest.len() - rest.trim_start().len();
    let offset = base + leading;
    let trimmed = masked.get(offset..)?;
    let (simple_base, simple) = if let Some(after) = trimmed.strip_prefix("mut").filter(|after| {
        after
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_whitespace())
    }) {
        let after_mut = after.len() - after.trim_start().len();
        (offset + "mut".len() + after_mut, after.trim_start())
    } else {
        (offset, trimmed)
    };
    Some((simple_base, simple))
}

fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (index, character) in text[open..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Literal arguments of `make_bag(20)` from a call that starts at `call_start`.
pub(super) fn twin_call_site_args(text: &str, call_start: usize, callee: &str) -> Vec<String> {
    let suffix = &text[call_start..];
    activation::call_arguments(suffix, callee)
        .unwrap_or_default()
        .into_iter()
        .map(|arg| arg.trim().to_string())
        .collect()
}

#[cfg(test)]
mod tests;
