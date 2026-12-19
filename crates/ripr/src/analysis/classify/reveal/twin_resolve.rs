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
    twin_imported_callee_key(test_body, callee).unwrap_or_else(|| callee.to_string())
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

/// When exactly one `use` in `test_body` binds `callee` to a module-qualified
/// path, the key without a `crate::`/`super::` prefix (`other::make_bag`).
pub(super) fn twin_imported_callee_key(test_body: &str, callee: &str) -> Option<String> {
    let mut resolved = Vec::new();
    for import in flattened_use_paths(test_body) {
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

/// A nested `fn name(..) { .. }` in the test body, when present.
pub(super) fn twin_local_fn_body(test_body: &str, name: &str) -> Option<String> {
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
            let after = masked[to..].trim_start();
            if !after.starts_with('(') {
                continue;
            }
            let open = after.find('{')?;
            let close = matching_brace(after, open)?;
            return Some(after[open + 1..close].to_string());
        }
    }
    None
}

/// Right-hand side of `let name = |params| expr` or `let name = |params| { .. }`.
pub(super) fn twin_local_closure_rhs(test_body: &str, name: &str) -> Option<String> {
    let masked = mask_comments_and_strings(test_body);
    for (_, rest) in super::twin_let_patterns(&masked) {
        let simple = rest
            .strip_prefix("mut")
            .filter(|after| after.starts_with(char::is_whitespace))
            .map_or(rest, str::trim_start);
        let after = simple
            .strip_prefix(name)
            .filter(|tail| !tail.starts_with(|ch: char| twin_ident(ch)))?;
        let stmt = twin_statement(after.trim_start_matches('=').trim_start());
        let stmt = stmt.trim_start();
        if !stmt.starts_with('|') {
            continue;
        }
        let Some(first_pipe) = stmt.find('|') else {
            continue;
        };
        let Some(second_rel) = stmt[first_pipe + 1..].find('|') else {
            continue;
        };
        let second_pipe = first_pipe + 1 + second_rel;
        let body = stmt[second_pipe + 1..].trim_start();
        let body = if body.starts_with('{') {
            let close = matching_brace(body, 0)?;
            body[1..close].trim().to_string()
        } else {
            twin_statement(body).trim().to_string()
        };
        return Some(body);
    }
    None
}

/// When `body` is a single-parameter function and `args[0]` is a numeric
/// literal, keep only the branch that can run (`if x > N` with `x` below `N`
/// keeps the `else` arm).
pub(super) fn twin_body_for_literal_args(body: &str, args: &[String]) -> String {
    let first_arg = args
        .first()
        .map(|arg| arg.trim())
        .filter(|arg| twin_numeric_literal(arg));
    let Some(first_arg) = first_arg else {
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
    let threshold = masked[if_at..].strip_prefix(&if_arm).and_then(|rest| {
        rest.trim_start()
            .split(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
            .next()
            .filter(|digits| !digits.is_empty())
            .and_then(|digits| digits.parse::<i64>().ok())
    });
    let Some(threshold) = threshold else {
        return body.to_string();
    };
    let arg_value = first_arg
        .split(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
        .next()
        .and_then(|digits| digits.parse::<i64>().ok());
    let Some(arg_value) = arg_value else {
        return body.to_string();
    };
    if arg_value > threshold {
        return body.to_string();
    }
    let Some(else_rel) = masked[if_at..].find("else") else {
        return body.to_string();
    };
    let else_at = if_at + else_rel;
    let after_else = masked[else_at + 4..].trim_start();
    if after_else.starts_with('{') {
        if let Some(close) = matching_brace(after_else, 0) {
            return after_else[1..close].to_string();
        }
        return body.to_string();
    }
    twin_statement(after_else).to_string()
}

fn twin_fn_first_param(body: &str) -> Option<String> {
    let open = body.find('(')?;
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
    if name.is_empty() || name == "mut" || name == "ref" {
        return None;
    }
    Some(name.to_string())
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
    let call = format!("{callee}(");
    activation::call_arguments(suffix, &call)
        .unwrap_or_default()
        .into_iter()
        .map(|arg| arg.trim().to_string())
        .collect()
}
