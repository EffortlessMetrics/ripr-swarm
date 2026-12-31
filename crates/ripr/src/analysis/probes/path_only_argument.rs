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
//!
//! A value-family probe (a returned `x.compare_exchange(..).is_ok()`, a
//! `x.load(..) > 0` predicate) uses the stricter
//! `only_atomic_operation_ordering_differs`: each changed variant must also be
//! a whole argument of an atomic operation call on the same line, because an
//! `Ordering` that is itself a returned or stored value is observable. An
//! argument on its own line of a multi-line call has no visible call, so that
//! value-family form keeps its family (it is not promoted by this rule either).

const ATOMIC_ORDERING_VARIANTS: &[&str] = &["Relaxed", "Release", "Acquire", "AcqRel", "SeqCst"];

/// The `std::sync::atomic` operations whose `Ordering` arguments choose memory
/// ordering only: on one thread the value each returns or stores is the same
/// under every valid ordering. An ordering that is invalid for the operation
/// panics, which a test could see, so an edit here is read as unknown, never
/// as unobserved.
const ATOMIC_ORDERING_OPERATIONS: &[&str] = &[
    "load",
    "store",
    "swap",
    "compare_exchange",
    "compare_exchange_weak",
    "compare_and_swap",
    "fetch_add",
    "fetch_sub",
    "fetch_and",
    "fetch_nand",
    "fetch_or",
    "fetch_xor",
    "fetch_max",
    "fetch_min",
    "fetch_update",
    "fetch_not",
    "fetch_ptr_add",
    "fetch_ptr_sub",
    "fetch_byte_add",
    "fetch_byte_sub",
    "fence",
    "compiler_fence",
];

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

/// True when the edit from `before` to `after` changes only atomic `Ordering`
/// variants, and each changed variant is a direct argument of an atomic
/// operation call (`x.load(Ordering::Acquire)`, `fence(Ordering::SeqCst)`).
///
/// Stricter than [`only_atomic_ordering_differs`]: it is the rule for a
/// value-family probe (a returned `x.compare_exchange(..).is_ok()`), where an
/// `Ordering` that is itself the value (`fn ord() -> Ordering {
/// Ordering::Release }`, `Config { order: Ordering::Relaxed }`, `f(Ordering::Release)`)
/// is observable by an exact assertion and must keep its family.
pub(super) fn only_atomic_operation_ordering_differs(before: &str, after: &str) -> bool {
    if !only_atomic_ordering_differs(before, after) {
        return false;
    }
    let before = tokens(before);
    let after = tokens(after);
    before
        .iter()
        .zip(&after)
        .enumerate()
        .filter(|(_, (old, new))| old != new)
        .all(|(at, _)| {
            is_atomic_operation_argument(&after, at) && is_atomic_operation_argument(&before, at)
        })
}

/// Whether `tokens[at]` is a whole argument of an atomic operation call: a
/// `(` or `,` before it, a `,` or `)` after it, and the call it sits in
/// spelled as `.<operation>(` or `<path>fence(`.
fn is_atomic_operation_argument(tokens: &[String], at: usize) -> bool {
    let (Some(previous), Some(next)) = (
        at.checked_sub(1).and_then(|i| tokens.get(i)),
        tokens.get(at + 1),
    ) else {
        return false;
    };
    if !matches!(previous.as_str(), "(" | ",") || !matches!(next.as_str(), "," | ")") {
        return false;
    }
    // The unmatched `(` that opens the call this argument belongs to.
    let mut depth = 0usize;
    let mut open = None;
    for index in (0..at).rev() {
        match tokens[index].as_str() {
            ")" | "]" | "}" => depth += 1,
            "(" | "[" | "{" if depth > 0 => depth -= 1,
            "(" => {
                open = Some(index);
                break;
            }
            "[" | "{" => return false,
            _ => {}
        }
    }
    let Some(callee) = open
        .and_then(|open| open.checked_sub(1))
        .and_then(|i| tokens.get(i).map(|t| (i, t)))
    else {
        return false;
    };
    let (callee_at, callee) = callee;
    let method = callee_at
        .checked_sub(1)
        .and_then(|i| tokens.get(i))
        .is_some_and(|dot| dot == ".");
    let name = callee.rsplit("::").next().unwrap_or(callee);
    if method {
        return ATOMIC_ORDERING_OPERATIONS.contains(&name)
            && !matches!(name, "fence" | "compiler_fence");
    }
    // A free fence: `fence(..)`, `atomic::fence(..)` or
    // `std::sync::atomic::compiler_fence(..)`.
    matches!(name, "fence" | "compiler_fence")
        && callee
            .rsplit("::")
            .nth(1)
            .is_none_or(|module| module == "atomic")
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
        if crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':' {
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
