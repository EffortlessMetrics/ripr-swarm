//! Changed arguments a value assertion cannot observe by construction (#9080).
//!
//! `compare_exchange(0, v, Ordering::AcqRel, ..)` rewritten to
//! `Ordering::Release` changes memory-ordering semantics, not any value a test
//! can compare. A strong whole-object or exact-value oracle on the reached
//! function says nothing about it, so the probe builder demotes such an edit to
//! `static_unknown` instead of seeding a value or effect family (the sibling
//! multi-line and `let`-bound forms of the same edit already carry it). This
//! module is the one rule that decides whether an edit is confined to
//! `std::sync::atomic::Ordering` variants.
//!
//! The rule is deliberately narrow and fail-closed: it reports `true` only
//! when `before` and `after` tokenize to the same shape and every differing
//! token pair is a qualified atomic ordering variant (`Ordering::Release`,
//! `atomic::Ordering::SeqCst`). A bare `Release` is not claimed (it could be
//! another enum), and any other edit on the line leaves the probe untouched.

const ATOMIC_ORDERING_VARIANTS: &[&str] = &["Relaxed", "Release", "Acquire", "AcqRel", "SeqCst"];

/// True when the edit from `before` to `after` changes only atomic
/// `Ordering` variant arguments.
pub(super) fn only_atomic_ordering_differs(before: &str, after: &str) -> bool {
    // Fail closed: literals and comments are not code, so a changed string
    // or comment must never read as an ordering swap.
    let opaque =
        |text: &str| text.contains(['"', '\'']) || text.contains("//") || text.contains("/*");
    if opaque(before) || opaque(after) {
        return false;
    }
    let before = tokens(before);
    let after = tokens(after);
    if before.len() != after.len() {
        return false;
    }
    let mut differed = false;
    for (old, new) in before.iter().zip(&after) {
        if old == new {
            continue;
        }
        if !(is_atomic_ordering_path(old) && is_atomic_ordering_path(new)) {
            return false;
        }
        differed = true;
    }
    differed
}

fn is_atomic_ordering_path(token: &str) -> bool {
    let mut segments = token.rsplit("::");
    let Some(variant) = segments.next() else {
        return false;
    };
    // Bare `Ordering::X` or `atomic::Ordering::X` only; `cmp::Ordering` and
    // user-defined `my::Ordering` are other types.
    segments.next() == Some("Ordering")
        && matches!(segments.next(), None | Some("atomic"))
        && ATOMIC_ORDERING_VARIANTS.contains(&variant)
}

/// Splits into `::`-joined path tokens and single punctuation characters,
/// dropping whitespace.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == ':' {
            current.push(ch);
            continue;
        }
        if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
        if !ch.is_whitespace() {
            out.push(ch.to_string());
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests;
