//! #18869: an error payload pins the changed throw only when the call the
//! assertion observes is a call of the owner.
//!
//! `assert.throws(() => parseStrict(''), { message: 'invalid media type' })`
//! in a test that also calls `parse(...)` relates the test to `parse`, but the
//! payload observes `parseStrict`, which throws its own error. That payload
//! says nothing about a changed message in `parse`.

/// Whether `observed` makes at least one call and none of its calls names
/// one of `owner_names`, so the payload observes another function. A shape
/// with no recognisable call (a bare function value, a promise local) is
/// left to the existing reading.
pub(super) fn observes_only_other_calls(observed: &str, owner_names: &[String]) -> bool {
    let mut any_call = false;
    for name in called_names(observed) {
        if owner_names.iter().any(|owner| owner == name) {
            return false;
        }
        any_call = true;
    }
    any_call
}

/// Whether `text` calls one of `owner_names`.
pub(super) fn calls_any(text: &str, owner_names: &[String]) -> bool {
    called_names(text)
        .into_iter()
        .any(|name| owner_names.iter().any(|owner| owner == name))
}

/// The names called in `observed`: an identifier directly followed by `(`,
/// bare or after a `.`. String and template literals are skipped, and so
/// are keywords that take a parenthesised operand.
fn called_names(observed: &str) -> Vec<&str> {
    const NOT_CALLS: [&str; 10] = [
        "async", "await", "function", "if", "for", "while", "switch", "catch", "return", "typeof",
    ];
    let bytes = observed.as_bytes();
    let mut names = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            let name = &observed[start..i];
            if observed[i..].trim_start().starts_with('(') && !NOT_CALLS.contains(&name) {
                names.push(name);
            }
        } else if b == b'"' || b == b'\'' || b == b'`' {
            i += 1;
            while i < bytes.len() && bytes[i] != b {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    names
}

#[cfg(test)]
mod tests;
